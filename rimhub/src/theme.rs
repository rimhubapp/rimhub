//! Themes: a few colours each (background, text, accent, brand), from which rune-kit derives every
//! token, plus the lightness the category colours are drawn at so they read on that background.
//!
//! The built-ins are RimStack's Dark (here Midnight, the default), RimHub's own warm dark and
//! light, RimStack's OLED and Light (here Daylight) palettes, and a high-contrast one. A `theme.json` in the app's folder
//! adds the player's own:
//!
//! ```json
//! { "name": "Ember", "base": "rimhub-dark", "bg": "#201a16", "fg": "#f1e8dc", "accent": "#c8643c" }
//! ```
//!
//! Every key is optional: what's missing comes from `base` (Midnight when unnamed).
//!
//! The view installs the theme in use at the start of each run (`install`), and `ui::kit()`
//! hands out its kit, so panel code takes colours from `ui::kit()` / `k: &Kit` as before.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use rune::{Color, color::hex, oklch};
use rune_kit::{Kit, PaletteFocus, PaletteSeed};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeName {
    RimhubDark,
    RimhubLight,
    /// RimStack's cool slate-navy dark, and RimHub's default.
    #[default]
    Midnight,
    Oled,
    Daylight,
    Contrast,
    /// The player's `theme.json`.
    Own,
}

impl ThemeName {
    /// The built-ins, in the order the picker shows them. `Own` joins them when its file exists.
    pub const BUILT_IN: [ThemeName; 6] = [
        ThemeName::Midnight,
        ThemeName::RimhubDark,
        ThemeName::RimhubLight,
        ThemeName::Oled,
        ThemeName::Daylight,
        ThemeName::Contrast,
    ];

    pub fn key(self) -> &'static str {
        match self {
            ThemeName::RimhubDark => "rimhub-dark",
            ThemeName::RimhubLight => "rimhub-light",
            ThemeName::Midnight => "midnight",
            ThemeName::Oled => "oled",
            ThemeName::Daylight => "daylight",
            ThemeName::Contrast => "contrast",
            ThemeName::Own => "own",
        }
    }

    pub fn from_key(key: &str) -> Option<ThemeName> {
        Self::BUILT_IN
            .into_iter()
            .chain([ThemeName::Own])
            .find(|t| t.key() == key)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: ThemeName,
    pub label: String,
    pub bg: Color,
    pub fg: Color,
    pub accent: Color,
    /// The hub mark and anything else that is RimHub's own.
    pub brand: Color,
    /// Stronger secondary text, borders and focus rings.
    pub high_contrast: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surfaces {
    pub bar: Color,
    pub panel: Color,
    pub win: Color,
    pub well: Color,
    pub seg: Color,
    pub ctl: Color,
    pub ctl_hi: Color,
    pub chosen: Color,
    pub focus: Color,
    pub moved: Color,
}

fn rgb(text: &str) -> Color {
    hex(text).unwrap_or(Color::BLACK)
}

impl Theme {
    pub fn built_in(name: ThemeName) -> Theme {
        let (label, bg, fg, accent, brand, high_contrast) = match name {
            // RimHub's first colours: RimStack's warm "Rim" dark.
            ThemeName::RimhubDark => (
                "RimHub Dark",
                "#1c1b19",
                "#ede9e2",
                "#5466c8",
                "#e2bb7c",
                false,
            ),
            ThemeName::RimhubLight => (
                "RimHub Light",
                "#f4f1ea",
                "#22201c",
                "#3b50b8",
                "#8a5a1c",
                false,
            ),
            // RimStack's Dark, the default: cool slate navy, colour kept for Play and warnings.
            ThemeName::Midnight | ThemeName::Own => (
                "Midnight", "#1c1f2c", "#eef0f7", "#4161d6", "#dcbc8e", false,
            ),
            ThemeName::Oled => ("OLED", "#0b0b0a", "#f3efe8", "#0f7572", "#dfb98a", false),
            ThemeName::Daylight => (
                "Daylight", "#f5f5f7", "#1d1d1f", "#1f63c2", "#7a4d22", false,
            ),
            ThemeName::Contrast => (
                "High contrast",
                "#000000",
                "#ffffff",
                "#ffd84a",
                "#ffd84a",
                true,
            ),
        };
        Theme {
            name,
            label: label.into(),
            bg: rgb(bg),
            fg: rgb(fg),
            accent: rgb(accent),
            brand: rgb(brand),
            high_contrast,
        }
    }

    /// The player's theme from `theme.json`'s text; `None` when it isn't a JSON object.
    pub fn own(json: &str) -> Option<Theme> {
        let file: Value = serde_json::from_str(json).ok()?;
        let file = file.as_object()?;
        let get = |key: &str| file.get(key).and_then(Value::as_str);
        let base = get("base")
            .and_then(ThemeName::from_key)
            .filter(|t| *t != ThemeName::Own)
            .unwrap_or_default();
        let mut theme = Theme::built_in(base);
        theme.name = ThemeName::Own;
        theme.label = get("name").unwrap_or("Your theme").to_owned();
        for (key, slot) in [
            ("bg", &mut theme.bg),
            ("fg", &mut theme.fg),
            ("accent", &mut theme.accent),
            ("brand", &mut theme.brand),
        ] {
            if let Some(c) = get(key).and_then(hex) {
                *slot = Color { a: 1.0, ..c };
            }
        }
        if let Some(on) = file.get("high_contrast").and_then(Value::as_bool) {
            theme.high_contrast = on;
        }
        Some(theme)
    }

    pub fn is_dark(&self) -> bool {
        self.fg.luminance() > self.bg.luminance()
    }

    /// Lightness and chroma of the category colours: lighter on dark backgrounds, darker on
    /// light ones, so each keeps at least 3:1 against the panel it sits on.
    pub fn hue_tone(&self) -> (f32, f32) {
        match (self.is_dark(), self.high_contrast) {
            (true, false) => (0.74, 0.11),
            (true, true) => (0.84, 0.13),
            (false, false) => (0.52, 0.13),
            (false, true) => (0.42, 0.14),
        }
    }

    /// Category colours: RimStack's curated swatches on built-in themes so categories stay
    /// distinct, harmonious, and >= 3:1 against every panel and row surface.
    pub fn hue(&self, at: usize) -> Color {
        const DARK_SWATCHES: [&str; 9] = [
            "#a58cf0", "#aab5c6", "#6f8ff0", "#6fd08a", "#4cc6f2", "#ee82bb", "#3fcab6", "#b6d84e",
            "#b0b0ba",
        ];
        const LIGHT_SWATCHES: [&str; 9] = [
            "#605299", "#505b68", "#356b91", "#3f732b", "#257096", "#91406b", "#307369", "#5c6e18",
            "#5a5a63",
        ];
        if self.name == ThemeName::Own {
            let (l, c) = self.hue_tone();
            return oklch(l, c, 35.0 + at as f32 * 39.0);
        }
        let table = if self.is_dark() {
            &DARK_SWATCHES
        } else {
            &LIGHT_SWATCHES
        };
        rgb(table[at % table.len()])
    }

    /// RimStack's 3-tier surface depth and selection/focus/moved tokens.
    pub fn surfaces(&self) -> Surfaces {
        match self.name {
            ThemeName::Midnight => Surfaces {
                bar: rgb("#111319"),
                panel: rgb("#161822"),
                win: rgb("#1c1f2c"),
                well: rgb("#10121a"),
                seg: rgb("#13151e"),
                ctl: rgb("#33384e"),
                ctl_hi: rgb("#434964"),
                chosen: rgb("#253261"),
                focus: rgb("#7f9bff"),
                moved: rgb("#82b4ff"),
            },
            ThemeName::RimhubDark => Surfaces {
                bar: rgb("#121110"),
                panel: rgb("#161513"),
                win: rgb("#1c1b19"),
                well: rgb("#131211"),
                seg: rgb("#141311"),
                ctl: rgb("#2d2b27"),
                ctl_hi: rgb("#3b3833"),
                chosen: rgb("#272c4c"),
                focus: rgb("#a3b0f5"),
                moved: rgb("#a3b0f5"),
            },
            ThemeName::Oled => Surfaces {
                bar: rgb("#121211"),
                panel: rgb("#060606"),
                win: rgb("#0b0b0a"),
                well: rgb("#000000"),
                seg: rgb("#0e0d0c"),
                ctl: rgb("#22211f"),
                ctl_hi: rgb("#32312e"),
                chosen: rgb("#062f2e"),
                focus: rgb("#3fc4bc"),
                moved: rgb("#6cb0ff"),
            },
            ThemeName::Daylight => Surfaces {
                bar: rgb("#e3e3e7"),
                panel: rgb("#ececef"),
                win: rgb("#f5f5f7"),
                well: rgb("#ffffff"),
                seg: rgb("#dadade"),
                ctl: rgb("#d5d5da"),
                ctl_hi: rgb("#ffffff"),
                chosen: rgb("#c6d5ec"),
                focus: rgb("#1f63c2"),
                moved: rgb("#1558b0"),
            },
            ThemeName::RimhubLight => Surfaces {
                bar: rgb("#e7e2d7"),
                panel: rgb("#ece8df"),
                win: rgb("#f4f1ea"),
                well: rgb("#ffffff"),
                seg: rgb("#e0dbd0"),
                ctl: rgb("#dbd5c9"),
                ctl_hi: rgb("#ffffff"),
                chosen: rgb("#d4dcf2"),
                focus: rgb("#3b50b8"),
                moved: rgb("#2d46a8"),
            },
            ThemeName::Contrast => Surfaces {
                bar: rgb("#000000"),
                panel: rgb("#080808"),
                win: rgb("#000000"),
                well: rgb("#000000"),
                seg: rgb("#121212"),
                ctl: rgb("#1c1c1c"),
                ctl_hi: rgb("#2c2c2c"),
                chosen: rgb("#3b3200"),
                focus: rgb("#ffd84a"),
                moved: rgb("#ffd84a"),
            },
            ThemeName::Own if self.is_dark() => Surfaces {
                bar: mix(self.bg, Color::BLACK, 0.38),
                panel: mix(self.bg, Color::BLACK, 0.22),
                win: self.bg,
                well: mix(self.bg, Color::BLACK, 0.44),
                seg: mix(self.bg, Color::BLACK, 0.32),
                ctl: mix(self.bg, self.fg, 0.12),
                ctl_hi: mix(self.bg, self.fg, 0.20),
                chosen: mix(self.bg, self.accent, 0.34),
                focus: mix(self.accent, Color::WHITE, 0.35),
                moved: mix(self.accent, Color::WHITE, 0.45),
            },
            ThemeName::Own => Surfaces {
                bar: mix(self.bg, self.fg, 0.08),
                panel: mix(self.bg, self.fg, 0.04),
                win: self.bg,
                well: Color::WHITE,
                seg: mix(self.bg, self.fg, 0.11),
                ctl: mix(self.bg, self.fg, 0.14),
                ctl_hi: Color::WHITE,
                chosen: mix(self.bg, self.accent, 0.20),
                focus: self.accent,
                moved: self.accent,
            },
        }
    }

    pub fn kit(&self) -> Kit {
        let seed = PaletteSeed {
            bg: self.bg,
            fg: self.fg,
            accent: self.accent,
        };
        let sf = self.surfaces();
        let mut k = if self.high_contrast {
            let mut k = Kit::from_palette_focus(seed, PaletteFocus::Accent);
            // Secondary text and edges move most of the way to the text colour, in steps a
            // reader can tell apart: name, then key or label, then description, then hint.
            let toward = |t: f32| mix(self.bg, self.fg, t);
            k.c.text_muted = toward(0.80);
            k.c.text_faint = toward(0.62);
            // Placeholders sit well below the typed value (full strength) but still read.
            k.c.text_weak = toward(0.46);
            k.c.icon_muted = k.c.text_muted;
            k.c.icon_faint = k.c.text_faint;
            k.c.icon_weaker = k.c.text_faint;
            k.c.border_weak = toward(0.50);
            k.c.border_base = toward(0.85);
            k.c.border_strong = self.fg;
            k.c.std_border = toward(0.85);
            // The chosen segment or pill is a different surface from the ones beside it, not
            // only a thinner outline: the groove is raised grey, the chosen pill lighter still.
            k.c.layer_01 = toward(0.06);
            k.c.layer_02 = toward(0.16);
            k.c.hover = self.fg.alpha(0.16);
            k.c.pressed = self.fg.alpha(0.24);
            k
        } else {
            Kit::from_palette(seed)
        };
        k.c.bg_deep = sf.bar;
        k.c.bg_base = sf.win;
        k.c.border_focus = sf.focus;
        match self.name {
            ThemeName::Midnight => {
                k.c.text_accent = rgb("#9bc4ff");
                k.c.info.fg = rgb("#7fb8ff");
                k.c.danger.fg = rgb("#ff7075");
                k.c.warning.fg = rgb("#f2b04e");
                k.c.success.fg = rgb("#62d08f");
                k.c.border_weak = rgb("#2f3449");
                k.c.border_base = rgb("#3b415c");
            }
            ThemeName::RimhubDark => {
                k.c.text_accent = rgb("#adb9fa");
                k.c.info.fg = rgb("#9bb3fa");
                k.c.danger.fg = rgb("#ff7b6b");
                k.c.warning.fg = rgb("#f2b04a");
                k.c.success.fg = rgb("#8fce7a");
                k.c.border_weak = rgb("#34322d");
            }
            ThemeName::Oled => {
                k.c.text_accent = rgb("#6ee0d8");
                k.c.info.fg = rgb("#6ee0d8");
                k.c.danger.fg = rgb("#ff6b62");
                k.c.warning.fg = rgb("#f5b13f");
                k.c.success.fg = rgb("#7fd070");
                k.c.border_weak = rgb("#262523");
            }
            ThemeName::Daylight => {
                k.c.text_accent = rgb("#104896");
                k.c.info.fg = rgb("#104896");
                k.c.danger.fg = rgb("#ab241e");
                k.c.warning.fg = rgb("#824b00");
                k.c.success.fg = rgb("#14682a");
                k.c.border_weak = rgb("#bebec6");
                k.c.text_muted = rgb("#44444c");
                k.c.text_weak = k.c.text_muted;
                k.c.icon_muted = k.c.text_muted;
            }
            ThemeName::RimhubLight => {
                k.c.text_accent = rgb("#243d96");
                k.c.info.fg = rgb("#243d96");
                k.c.danger.fg = rgb("#ab241e");
                k.c.warning.fg = rgb("#824b00");
                k.c.success.fg = rgb("#14682a");
                k.c.border_weak = rgb("#c2bcb0");
                k.c.text_muted = rgb("#46423a");
                k.c.text_weak = k.c.text_muted;
                k.c.icon_muted = k.c.text_muted;
            }
            ThemeName::Contrast => {
                k.c.text_accent = rgb("#ffd84a");
                k.c.info.fg = rgb("#7fd4ff");
                k.c.danger.fg = rgb("#ff7075");
                k.c.warning.fg = rgb("#ffd84a");
                k.c.success.fg = rgb("#62d08f");
            }
            ThemeName::Own => {
                k.c.text_accent = sf.moved;
                k.c.info.fg = sf.moved;
            }
        }
        k.c.info.bg = k.c.info.fg.alpha(0.14);
        k.c.info.icon = k.c.info.fg;
        k.c.info.border = k.c.info.fg.alpha(0.35);
        k.c.danger.bg = k.c.danger.fg.alpha(0.14);
        k.c.danger.icon = k.c.danger.fg;
        k.c.danger.border = k.c.danger.fg.alpha(0.35);
        k.c.warning.bg = k.c.warning.fg.alpha(0.14);
        k.c.warning.icon = k.c.warning.fg;
        k.c.warning.border = k.c.warning.fg.alpha(0.35);
        k.c.success.bg = k.c.success.fg.alpha(0.14);
        k.c.success.icon = k.c.success.fg;
        k.c.success.border = k.c.success.fg.alpha(0.35);
        // Primary actions (Play, Keep sort) use the theme's accent rather than white-on-dark
        // contrast fill, matching RimStack's blue Play button and keeping high-contrast readable.
        let ink = if self.accent.luminance() > 0.35 {
            Color::BLACK
        } else {
            Color::WHITE
        };
        k.c.bg_icon_button_contrast = self.accent;
        k.c.submit_fg = ink;
        k.c.submit_icon = ink;
        k.c.submit_highlight = Color::WHITE.alpha(0.18);
        k.c.submit_hover = Color::WHITE.alpha(0.12);
        k.c.contrast_pressed = Color::BLACK.alpha(0.16);
        // Helper text and hints keep 4.5:1 on every surface they sit on; the track of a switch
        // that is off keeps 3:1 against the page, so it never reads as part of it.
        let surfaces = [sf.win, sf.panel, sf.seg];
        k.c.text_faint = at_least(k.c.text_faint, self.fg, &surfaces, 4.5);
        k.c.text_weak = at_least(k.c.text_weak, self.fg, &surfaces, 4.5);
        if !self.is_dark() || self.high_contrast {
            k.c.layer_04 = at_least(k.c.layer_04, self.fg, &[sf.win, sf.panel], 3.0);
        }
        k
    }
}

fn ratio(a: Color, b: Color) -> f32 {
    let (a, b) = (a.luminance(), b.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `colour`, moved toward `to` just far enough to reach `want`:1 against every one of `on`.
fn at_least(colour: Color, to: Color, on: &[Color], want: f32) -> Color {
    let worst = |c: Color| on.iter().map(|&bg| ratio(c, bg)).fold(f32::MAX, f32::min);
    (0..=40)
        .map(|i| mix(colour, to, i as f32 / 40.0))
        .find(|&c| worst(c) >= want)
        .unwrap_or(to)
}

/// `t` of the way from `a` to `b`, in linear light.
fn mix(a: Color, b: Color, t: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: 1.0,
    }
}

/// The theme and text size the view runs with, and the kit built from them, kept per thread
/// (the UI thread, or a test's) so the kit is built once per change, not once per frame.
struct Current {
    theme: Theme,
    text_scale: f32,
    kit: Kit,
    surfaces: Surfaces,
}

thread_local! {
    static CURRENT: RefCell<Option<Current>> = const { RefCell::new(None) };
}

/// Makes `theme` at `text_scale` the one `kit()`, `surfaces()`, `brand()` and `hue()` answer with.
pub fn install(theme: &Theme, text_scale: f32) {
    CURRENT.with(|c| {
        let mut c = c.borrow_mut();
        if c.as_ref()
            .is_some_and(|c| c.theme == *theme && c.text_scale == text_scale)
        {
            return;
        }
        *c = Some(Current {
            kit: theme.kit().with_text_scale(text_scale),
            surfaces: theme.surfaces(),
            theme: theme.clone(),
            text_scale,
        });
    });
}

fn with<T>(f: impl FnOnce(&Current) -> T) -> T {
    CURRENT.with(|c| {
        if c.borrow().is_none() {
            let theme = Theme::built_in(ThemeName::default());
            *c.borrow_mut() = Some(Current {
                kit: theme.kit(),
                surfaces: theme.surfaces(),
                theme,
                text_scale: 1.0,
            });
        }
        f(c.borrow().as_ref().expect("installed above"))
    })
}

pub fn kit() -> Kit {
    with(|c| c.kit.clone())
}

pub fn surfaces() -> Surfaces {
    with(|c| c.surfaces)
}

pub fn current() -> Theme {
    with(|c| c.theme.clone())
}

/// The `at`th category's colour in the theme in use.
pub fn hue(at: usize) -> Color {
    with(|c| c.theme.hue(at))
}

/// `theme.json`, beside the layout in the app's folder.
pub fn own_path() -> Option<PathBuf> {
    crate::layout::default_path()?
        .parent()
        .map(|dir| dir.join("theme.json"))
}

pub fn read_own(path: &Path) -> Option<Theme> {
    Theme::own(&std::fs::read_to_string(path).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color, b: Color) -> f32 {
        let (a, b) = (a.luminance(), b.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_category_colour_reads_on_every_built_in_theme() {
        for name in ThemeName::BUILT_IN {
            let theme = Theme::built_in(name);
            let k = theme.kit();
            let sf = theme.surfaces();
            for at in 0..9 {
                for surface in [sf.win, sf.panel, k.c.layer_01] {
                    let ratio = contrast(theme.hue(at), surface);
                    assert!(ratio >= 3.0, "{name:?} category {at}: {ratio:.2}:1");
                }
            }
            assert!(contrast(k.c.text_base, k.c.bg_base) >= 7.0, "{name:?} text");
            assert!(
                contrast(k.c.text_muted, k.c.bg_base) >= 4.5,
                "{name:?} muted"
            );
            assert!(
                contrast(k.c.submit_fg, k.c.bg_icon_button_contrast) >= 4.5,
                "{name:?} submit button"
            );
        }
    }

    #[test]
    fn a_theme_file_fills_what_it_leaves_out_from_its_base() {
        let own =
            Theme::own(r##"{"name":"Ember","base":"rimhub-light","accent":"#c8643c"}"##).unwrap();
        let light = Theme::built_in(ThemeName::RimhubLight);
        assert_eq!(own.name, ThemeName::Own);
        assert_eq!(own.label, "Ember");
        assert_eq!(own.bg, light.bg);
        assert_ne!(own.accent, light.accent);
        assert!(!own.is_dark());
        assert_eq!(
            Theme::own("{}").unwrap().bg,
            Theme::built_in(ThemeName::default()).bg
        );
        assert_eq!(Theme::own("[1, 2]"), None);
        assert_eq!(Theme::own("not json"), None);
    }

    #[test]
    fn the_default_theme_is_rimstacks_midnight_and_the_warm_one_stays() {
        let t = Theme::built_in(ThemeName::default());
        assert_eq!(t.name, ThemeName::Midnight);
        assert_eq!(t.bg, crate::ui::hex(0x1c1f2c));
        assert_eq!(t.accent, crate::ui::hex(0x4161d6));
        let warm = Theme::built_in(ThemeName::RimhubDark);
        assert_eq!(warm.bg, crate::ui::hex(0x1c1b19));
        for name in ThemeName::BUILT_IN {
            assert_eq!(ThemeName::from_key(name.key()), Some(name));
        }
    }
}
