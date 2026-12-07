//! Themes: a few colours each (background, text, accent, brand), from which rune-kit derives every
//! token, plus the lightness the category colours are drawn at so they read on that background.
//!
//! The built-ins are RimHub's own warm dark and light, RimStack's Dark (here Midnight), OLED and
//! Light (here Daylight) palettes, and a high-contrast one. A `theme.json` in the app's folder
//! adds the player's own:
//!
//! ```json
//! { "name": "Ember", "base": "rimhub-dark", "bg": "#201a16", "fg": "#f1e8dc", "accent": "#c8643c" }
//! ```
//!
//! Every key is optional: what's missing comes from `base` (RimHub Dark when unnamed).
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
    #[default]
    RimhubDark,
    RimhubLight,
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
        ThemeName::RimhubDark,
        ThemeName::RimhubLight,
        ThemeName::Midnight,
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

fn rgb(text: &str) -> Color {
    hex(text).unwrap_or(Color::BLACK)
}

impl Theme {
    pub fn built_in(name: ThemeName) -> Theme {
        let (label, bg, fg, accent, brand, high_contrast) = match name {
            // The colours RimHub always had: RimStack's warm "Rim" dark.
            ThemeName::RimhubDark | ThemeName::Own => (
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
            ThemeName::Midnight => (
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

    pub fn hue(&self, at: usize) -> Color {
        let (l, c) = self.hue_tone();
        oklch(l, c, 35.0 + at as f32 * 39.0)
    }

    pub fn kit(&self) -> Kit {
        let seed = PaletteSeed {
            bg: self.bg,
            fg: self.fg,
            accent: self.accent,
        };
        if !self.high_contrast {
            return Kit::from_palette(seed);
        }
        let mut k = Kit::from_palette_focus(seed, PaletteFocus::Accent);
        // Secondary text and edges move most of the way to the text colour.
        let toward = |t: f32| mix(self.bg, self.fg, t);
        k.c.text_muted = toward(0.88);
        k.c.text_faint = toward(0.78);
        k.c.text_weak = k.c.text_muted;
        k.c.icon_muted = k.c.text_muted;
        k.c.icon_faint = k.c.text_faint;
        k.c.icon_weaker = k.c.text_faint;
        k.c.border_weak = toward(0.55);
        k.c.border_base = toward(0.65);
        k.c.border_strong = toward(0.8);
        k.c.std_border = toward(0.65);
        k.c.hover = self.fg.alpha(0.16);
        k.c.pressed = self.fg.alpha(0.24);
        k
    }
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
}

thread_local! {
    static CURRENT: RefCell<Option<Current>> = const { RefCell::new(None) };
}

/// Makes `theme` at `text_scale` the one `kit()`, `brand()` and `hue()` answer with.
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
            for at in 0..9 {
                for surface in [k.c.bg_base, k.c.layer_01] {
                    let ratio = contrast(theme.hue(at), surface);
                    assert!(ratio >= 3.0, "{name:?} category {at}: {ratio:.2}:1");
                }
            }
            assert!(contrast(k.c.text_base, k.c.bg_base) >= 7.0, "{name:?} text");
            assert!(
                contrast(k.c.text_muted, k.c.bg_base) >= 4.5,
                "{name:?} muted"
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
            Theme::built_in(ThemeName::RimhubDark).bg
        );
        assert_eq!(Theme::own("[1, 2]"), None);
        assert_eq!(Theme::own("not json"), None);
    }

    #[test]
    fn the_default_theme_keeps_rimhubs_original_colours() {
        let t = Theme::built_in(ThemeName::default());
        assert_eq!(t.bg, crate::ui::hex(0x1c1b19));
        assert_eq!(t.accent, crate::ui::hex(0x5466c8));
        for name in ThemeName::BUILT_IN {
            assert_eq!(ThemeName::from_key(name.key()), Some(name));
        }
    }
}
