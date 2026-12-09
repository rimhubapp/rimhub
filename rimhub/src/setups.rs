//! Sharing a workbench setup: every tab's layout, how the screens are navigated, and (when the
//! sharer chooses) the theme, as one line of text to paste in Discord, a forum or a guide.
//!
//! The code is `RIMHUB-SETUP-1:` followed by the setup's JSON in URL-safe base64, so it survives
//! chat apps that mangle quotes and line breaks. Plain JSON (a saved `layout.json`, or a setup
//! someone wrote by hand) is accepted too. A pasted code is a stranger's text: it is size-capped,
//! every layout is sanitized, and a theme that names the sharer's own `theme.json` is ignored.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::language::tr;
use crate::layout::{self, Workspace};
use crate::prefs::Nav;
use crate::theme::ThemeName;
use crate::tr;

/// Serde's default for `include_theme` on import: a sharer's theme comes along unless refused.
pub fn yes() -> bool {
    true
}

pub const PREFIX: &str = "RIMHUB-SETUP-1:";
/// Far more than any real setup; a paste past it is not a setup.
const MOST: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    /// What the sharer called it ("Kiwi's compact"), shown when it's applied.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub workspace: Workspace,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nav: Option<Nav>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<ThemeName>,
}

/// What an import replaced, so it can be put back.
#[derive(Clone, Debug, PartialEq)]
pub struct Before {
    pub workspace: Workspace,
    pub nav: Nav,
    pub theme: ThemeName,
}

impl Setup {
    pub fn of(app: &App, name: &str, with_theme: bool) -> Setup {
        let theme = app.settings.prefs.theme;
        Setup {
            name: name.trim().to_owned(),
            workspace: app.workspace(),
            nav: Some(app.settings.prefs.nav),
            // The player's own theme lives in a file on their PC: it can't travel in a code.
            theme: (with_theme && theme != ThemeName::Own).then_some(theme),
        }
    }

    pub fn encode(&self) -> String {
        let json = serde_json::to_vec(self).unwrap_or_default();
        format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(json))
    }
}

/// A setup from a pasted code, a setup's JSON, or a plain `layout.json`.
pub fn decode(text: &str) -> Result<Setup, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(tr("Paste a RimHub setup code first").into());
    }
    if text.len() > MOST {
        return Err(tr("That's too long to be a RimHub setup").into());
    }
    let json = match text.find(PREFIX) {
        Some(at) => {
            // A chat app may wrap the code over lines, and people write around it ("here's
            // mine: … enjoy"). Rejoin the pieces after the prefix and keep the longest run of
            // them that decodes to JSON.
            let base64 = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
            let pieces: Vec<&str> = text[at + PREFIX.len()..]
                .split_whitespace()
                .map(|p| p.split(|c: char| !base64(c)).next().unwrap_or(""))
                .take_while(|p| !p.is_empty())
                .collect();
            (1..=pieces.len())
                .rev()
                .find_map(|n| {
                    let bytes = URL_SAFE_NO_PAD.decode(pieces[..n].concat()).ok()?;
                    let json = String::from_utf8(bytes).ok()?;
                    serde_json::from_str::<serde_json::Value>(&json).ok()?;
                    Some(json)
                })
                .ok_or(tr("That setup code is cut short or damaged"))?
        }
        None if text.starts_with('{') => text.to_owned(),
        None => {
            return Err(tr!(
                "That isn't a RimHub setup: a code starts with {}",
                PREFIX
            ));
        }
    };
    let mut setup = match serde_json::from_str::<Setup>(&json) {
        Ok(setup) => setup,
        // A layout file on its own is a setup without a name, navigation or theme.
        Err(_) => Setup {
            name: String::new(),
            workspace: layout::parse_workspace(&json).map_err(|_| {
                "That setup is for a different version of RimHub, or damaged".to_string()
            })?,
            nav: None,
            theme: None,
        },
    };
    let w = &mut setup.workspace;
    w.screens.values_mut().for_each(|l| l.sanitize());
    w.screens.retain(|_, l| !l.is_empty());
    if setup.theme == Some(ThemeName::Own) {
        setup.theme = None;
    }
    Ok(setup)
}

/// Applies `setup`, keeping what it replaced for `undo`. A theme the sharer included is applied
/// only when `with_theme`.
pub fn apply(app: &mut App, setup: Setup, with_theme: bool) -> Result<String, String> {
    let before = Before {
        workspace: app.workspace(),
        nav: app.settings.prefs.nav,
        theme: app.settings.prefs.theme,
    };
    // Applying a setup finishes any customizing: there's nothing left to cancel back to.
    app.customizing = None;
    app.restore_workspace(setup.workspace);
    app.layout_changed();
    if let Some(nav) = setup.nav {
        app.settings.set_nav(nav);
    }
    let mut themed = false;
    if with_theme && let Some(theme) = setup.theme {
        themed = app.settings.set_theme(theme).is_ok();
    }
    app.setup_before = Some(before);
    let name = &setup.name;
    Ok(match (name.is_empty(), themed) {
        (true, false) => tr("Applied the setup; Undo setup puts yours back").into(),
        (true, true) => tr("Applied the setup with its theme; Undo setup puts yours back").into(),
        (false, false) => tr!("Applied \"{}\"; Undo setup puts yours back", name),
        (false, true) => tr!(
            "Applied \"{}\" with its theme; Undo setup puts yours back",
            name
        ),
    })
}

pub fn undo(app: &mut App) -> Result<String, String> {
    let before = app
        .setup_before
        .take()
        .ok_or(tr("No imported setup to undo"))?;
    app.customizing = None;
    app.restore_workspace(before.workspace);
    app.layout_changed();
    app.settings.set_nav(before.nav);
    let _ = app.settings.set_theme(before.theme);
    Ok(tr("Your setup is back").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Action;
    use crate::layout::{Panel, Preset, Screen};
    use crate::model::Mods;
    use rimstack_core::mods::demo;

    fn app() -> App {
        App::with(Mods::new(demo::generate(20), demo::generate(30)), "test")
    }

    #[test]
    fn a_shared_code_rebuilds_every_tab_on_another_install_and_undo_puts_it_back() {
        let mut mine = app();
        mine.apply(&Action::Preset {
            preset: Preset::Focus,
        })
        .unwrap();
        mine.apply(&Action::Screen {
            screen: Screen::Downloads,
        })
        .unwrap();
        mine.apply(&Action::SetupExport {
            name: Some("Kiwi's compact".into()),
            include_theme: true,
        })
        .unwrap();
        let code = mine
            .clipboard
            .take()
            .expect("the code is on its way to the clipboard");
        assert!(code.starts_with(PREFIX) && !code.contains(char::is_whitespace));

        let mut theirs = app();
        let was = theirs.workspace();
        // Chat apps wrap long lines and add words around a pasted code.
        let pasted = format!("here's mine:\n{}\n{} enjoy", &code[..40], &code[40..]);
        theirs
            .apply(&Action::SetupImport {
                text: pasted,
                include_theme: true,
            })
            .unwrap();
        assert_eq!(theirs.workspace(), mine.workspace());
        assert_eq!(theirs.screen, Screen::Downloads);
        assert!(theirs.notice.contains("Kiwi's compact"));

        theirs.apply(&Action::SetupUndo).unwrap();
        assert_eq!(theirs.workspace(), was);
        assert!(theirs.apply(&Action::SetupUndo).is_err());
    }

    #[test]
    fn a_plain_layout_file_and_hand_written_json_import_too() {
        let mut a = app();
        let json = serde_json::to_string(&a.workspace()).unwrap();
        assert!(decode(&json).is_ok(), "a layout.json");
        let mut focus = app();
        focus
            .apply(&Action::Preset {
                preset: Preset::Focus,
            })
            .unwrap();
        let setup = Setup::of(&focus, "", false);
        let raw = serde_json::to_string(&setup).unwrap();
        a.apply(&Action::SetupImport {
            text: raw,
            include_theme: false,
        })
        .unwrap();
        assert_eq!(a.layout, Preset::Focus.layout());
        assert!(a.layout.contains(&Panel::Active));
    }

    #[test]
    fn broken_and_foreign_text_is_refused_in_words() {
        let mut a = app();
        for text in ["", "hello", "RIMHUB-SETUP-1:@@@", "RIMHUB-SETUP-1:aGVsbG8"] {
            let why = a
                .apply(&Action::SetupImport {
                    text: text.into(),
                    include_theme: true,
                })
                .unwrap_err();
            assert!(
                !why.is_empty() && !why.contains("Error("),
                "{text:?}: {why}"
            );
        }
        let huge = format!("{PREFIX}{}", "A".repeat(MOST));
        assert!(
            a.apply(&Action::SetupImport {
                text: huge,
                include_theme: true
            })
            .is_err()
        );
    }

    #[test]
    fn a_sharers_own_theme_file_never_travels() {
        let mut setup = Setup::of(&app(), "", true);
        setup.theme = Some(ThemeName::Own);
        assert_eq!(decode(&setup.encode()).unwrap().theme, None);
    }
}
