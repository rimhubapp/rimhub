//! The few glyphs rune-kit doesn't ship, drawn like RimStack's Lucide set (16-point, 1.25 stroke).

use rune::Icon;

use super::lucide;

const fn stroke(name: &'static str, body: &'static str) -> Icon {
    Icon {
        name,
        view: 16.0,
        body,
    }
}

pub static GRIP: Icon = stroke(
    "rs-grip",
    r#"<g fill="currentColor"><circle cx="6" cy="4" r="1.1"/><circle cx="10" cy="4" r="1.1"/><circle cx="6" cy="8" r="1.1"/><circle cx="10" cy="8" r="1.1"/><circle cx="6" cy="12" r="1.1"/><circle cx="10" cy="12" r="1.1"/></g>"#,
);
pub static MAXIMIZE: Icon = stroke(
    "rs-maximize",
    r#"<path d="M9.5 2.75H13.25V6.5M6.5 13.25H2.75V9.5M13.25 2.75L9.25 6.75M2.75 13.25L6.75 9.25" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static RESTORE: Icon = stroke(
    "rs-restore",
    r#"<path d="M13.25 6.5H9.5V2.75M2.75 9.5H6.5V13.25M9.5 6.5L13.5 2.5M6.5 9.5L2.5 13.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static CLOSE: Icon = stroke(
    "rs-close",
    r#"<path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>"#,
);
pub static UNDO: Icon = stroke(
    "rs-undo",
    r#"<path d="M5.5 9.5L2.5 6.5L5.5 3.5M2.5 6.5H10A3.5 3.5 0 0 1 10 13.5H7.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static REDO: Icon = stroke(
    "rs-redo",
    r#"<path d="M10.5 9.5L13.5 6.5L10.5 3.5M13.5 6.5H6A3.5 3.5 0 0 0 6 13.5H8.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static CHEVRON: Icon = stroke(
    "rs-chevron",
    r#"<path d="M6 4L10 8L6 12" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static CHEVRON_LEFT: Icon = stroke(
    "rs-chevron-left",
    r#"<path d="M10 4L6 8L10 12" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static CHEVRON_DOWN: Icon = stroke(
    "rs-chevron-down",
    r#"<path d="M4 6L8 10L12 6" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static ARROW_UP: Icon = stroke(
    "rs-arrow-up",
    r#"<path d="M8 13V3M4 7L8 3L12 7" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static ARROW_DOWN: Icon = stroke(
    "rs-arrow-down",
    r#"<path d="M8 3V13M4 9L8 13L12 9" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static BAN: Icon = stroke(
    "rs-ban",
    r#"<g fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"><circle cx="8" cy="8" r="5.5"/><path d="M4.1 4.1L11.9 11.9"/></g>"#,
);
/// Lucide's `trash-2` at RimHub's 16-unit size: moving folders to the Recycle Bin.
pub static TRASH: Icon = stroke(
    "rs-trash",
    r#"<path d="M2.5 4H13.5M6 4V2.75H10V4M3.75 4L4.5 13.25H11.5L12.25 4M6.75 6.75V10.75M9.25 6.75V10.75" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static CORNER_DOWN_RIGHT: Icon = stroke(
    "rs-corner-down-right",
    r#"<path d="M4 3.5V9.5H12.5M9.5 6.5L12.5 9.5L9.5 12.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
/// RimHub's mark: a hub with six spokes, the mods around it.
pub static HUB: Icon = stroke(
    "rs-hub",
    r#"<circle cx="8" cy="8" r="2.1" fill="currentColor"/><g stroke="currentColor" stroke-width="1.3" stroke-linecap="round"><path d="M8 5.2V2.6M8 10.8V13.4M10.4 6.6L12.7 5.3M5.6 9.4L3.3 10.7M10.4 9.4L12.7 10.7M5.6 6.6L3.3 5.3"/></g><g fill="currentColor"><circle cx="8" cy="2.1" r="1.1"/><circle cx="8" cy="13.9" r="1.1"/><circle cx="13.1" cy="5.05" r="1.1"/><circle cx="2.9" cy="10.95" r="1.1"/><circle cx="13.1" cy="10.95" r="1.1"/><circle cx="2.9" cy="5.05" r="1.1"/></g>"#,
);
/// Each panel's glyph, beside its title and in the tray.
pub fn panel(p: crate::layout::Panel) -> &'static Icon {
    use crate::layout::Panel;
    #[allow(unreachable_patterns)]
    match p {
        Panel::Inactive => &lucide::PACKAGE,
        Panel::Active => &lucide::LIST,
        Panel::Details => &lucide::INFO,
        Panel::Swipe => &lucide::LAYERS,
        Panel::Overview => &lucide::LAYOUT,
        Panel::Sort => &lucide::SORT,
        Panel::Settings => &lucide::SETTINGS,
        Panel::Lists => &lucide::SAVE,
        Panel::Downloads => &lucide::DOWNLOAD,
        Panel::Logs => &lucide::SCROLL,
        Panel::Saves => &lucide::SAVE,
        Panel::Stats => &lucide::BAR_CHART,
        Panel::ModSettings => &lucide::WRENCH,
        Panel::Timelapse => &lucide::CLOCK,
        Panel::Survey => &lucide::CHECK,
        Panel::Answers => &lucide::CHECK,
        Panel::Hub => &lucide::NEWSPAPER,
        // A panel added without a glyph of its own still gets one.
        _ => &lucide::LAYERS,
    }
}

/// Each category's glyph, as RimStack draws it.
pub fn category(c: rimstack_core::mods::list::Category) -> &'static Icon {
    use rimstack_core::mods::list::Category;
    match c {
        Category::Loaders => &lucide::PLUG,
        Category::Game => &lucide::GAMEPAD,
        Category::Libraries => &lucide::LIBRARY,
        Category::Content => &lucide::PACKAGE,
        Category::Patches => &lucide::WRENCH,
        Category::Textures => &lucide::IMAGE,
        Category::Sound => &lucide::MUSIC,
        Category::Interface => &lucide::LAYOUT,
        Category::Tweaks => &lucide::CLOCK,
        Category::Translations => &lucide::LANGUAGES,
        Category::Last => &lucide::TO_LAST,
    }
}
