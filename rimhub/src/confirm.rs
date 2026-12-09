//! The one confirmation RimHub asks before something it can't take back on its own: a message,
//! a button for the thing and one for Cancel, and (when the thing has a setting) "Don't show
//! this again". Whatever asks fills an [`Ask`] with the `Action`s to run either way and puts it
//! in `App::confirm`; the window shows it over everything (`ui::confirm`).
//!
//! Ticking "Don't show this again" and confirming puts the setting's key in `Prefs::dont_ask`
//! (the player's `settings.json`; never written by headless runs, whose settings have no path).
//! From then on the asker checks [`skipped`] and acts at once. Settings' "Ask before …" switches
//! (`Action::AskBefore`) take a key out again.

use crate::app::{Action, App};
use crate::language::tr;
use rimstack_core::base::translate::named;

/// The settings a confirmation can be told to skip: the key kept in `Prefs::dont_ask`, and the
/// switch in Settings that brings the confirmation back.
pub const SETTINGS: &[(&str, &str)] = &[(
    crate::unsubscribe::SETTING,
    named("Ask before unsubscribing"),
)];

/// A question waiting for the player.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    /// The key in `Prefs::dont_ask` that skips this question; `None` always asks.
    pub setting: Option<&'static str>,
    /// Already in the player's language.
    pub title: String,
    pub lines: Vec<String>,
    /// The confirming button's English text.
    pub go_label: &'static str,
    /// The confirming button is drawn as a destructive one.
    pub danger: bool,
    pub go: Action,
    pub cancel: Action,
    /// "Don't show this again" is ticked.
    pub dont_ask: bool,
}

/// Whether the player said not to ask before `setting`'s action.
pub fn skipped(s: &App, setting: &str) -> bool {
    s.settings.prefs.dont_ask.contains(setting)
}

fn known(what: &str) -> Result<&'static str, String> {
    SETTINGS
        .iter()
        .find(|(key, _)| *key == what)
        .map(|(key, _)| *key)
        .ok_or_else(|| {
            let keys: Vec<&str> = SETTINGS.iter().map(|(key, _)| *key).collect();
            crate::tr!(
                "Nothing called {} asks first; try {}",
                format!("{:?}", what),
                keys.join(", ")
            )
        })
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::ConfirmDontAsk { on } => {
            let ask = s
                .confirm
                .as_mut()
                .ok_or(tr("Nothing is waiting for an answer"))?;
            if ask.setting.is_none() {
                return Err(tr("This question is always asked").into());
            }
            ask.dont_ask = *on;
            Ok(match on {
                true => tr("This won't be asked again once you confirm"),
                false => tr("This will be asked again next time"),
            }
            .into())
        }
        Action::ConfirmYes => {
            let ask = s
                .confirm
                .take()
                .ok_or(tr("Nothing is waiting for an answer"))?;
            if ask.dont_ask
                && let Some(key) = ask.setting
                && s.settings.prefs.dont_ask.insert(key.to_owned())
            {
                s.settings.changed();
            }
            s.run(&ask.go)
        }
        Action::ConfirmNo => {
            let ask = s
                .confirm
                .take()
                .ok_or(tr("Nothing is waiting for an answer"))?;
            s.run(&ask.cancel)
        }
        Action::AskBefore { what, on } => {
            let key = known(what)?;
            let label = SETTINGS
                .iter()
                .find(|(k, _)| *k == key)
                .map_or("", |(_, label)| *label);
            let changed = match on {
                true => s.settings.prefs.dont_ask.remove(key),
                false => s.settings.prefs.dont_ask.insert(key.to_owned()),
            };
            if changed {
                s.settings.changed();
            }
            Ok(crate::tr!(
                "{}: {}",
                tr(label),
                if *on { tr("on") } else { tr("off") }
            ))
        }
        _ => unreachable!("only confirmation actions reach here"),
    }
}
