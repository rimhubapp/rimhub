//! What Details shows when no mod is selected: how the load order stands (Ready to play, or what
//! stands in the way), what is worth a look (To review), and what RimHub keeps for you (Saved in RimHub).
//! When the installed mods could not be read, it says so instead, and how to put it right.

use rune::{El, ScrollSpec, col, row, text};
use rune_kit::{Badge, Button, ButtonVariant, ControlSize, Kit, ScrollBar as _};

use super::cards::card;
use super::{act, lucide};
use crate::app::{Action, App};
use crate::language::tr;
use crate::model::Side;
use crate::workbench::Inspector;
use crate::{tr, tr_n};

/// More problems than this are left to the Issues view.
const FIRST_PROBLEMS: usize = 4;

pub fn body(s: &App, k: &Kit) -> El {
    if let Some(why) = &s.unread {
        return unread(why, k);
    }
    let (errors, advisories) = s.issues();
    let active = s.mods.list(Side::Active).len();
    let inactive = s.mods.list(Side::Inactive).len();
    let head = row()
        .key("overview-head")
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .child(Badge::new(tr!("RimWorld {}", s.mods.current_game())).build(k))
        .child(Badge::new(tr!("{} active", active)).build(k))
        .child(Badge::new(tr!("{} inactive", inactive)).build(k));
    col()
        .key("details-empty")
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .scroll(ScrollSpec::default())
        .child(head)
        .child(verdict(s, &errors, advisories.len(), k))
        .children(review(s, &errors, k))
        .child(kept(s, k))
        .child(
            text(tr("Select a mod to see it here"))
                .font(k.ty.small)
                .color(k.c.text_faint),
        )
        .scroll_bar(k)
}

/// A line of a card: a sentence and, when there is one, a small button that does something about it.
fn said(key: &str, says: String, button: Option<(&str, &str, Action)>, k: &Kit) -> El {
    row()
        .key(key.to_owned())
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(says)
                .font(k.ty.ui)
                .color(k.c.text_base)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .children(button.map(|(label, key, action)| {
            Button::new(label)
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| act(s, action.clone()))
                .build(k)
                .key(key.to_owned())
        }))
}

fn verdict(s: &App, errors: &[crate::model::Problem], advisories: usize, k: &Kit) -> El {
    let dirty = s.game.is_some() && s.mods.changes() != 0;
    let playable = errors.is_empty() && !dirty;
    let mut lines = col().w_full().gap(6.0);
    for (at, problem) in errors.iter().take(FIRST_PROBLEMS).enumerate() {
        let uid = problem.uid;
        lines = lines.child(said(
            &format!("overview-problem-{at}"),
            problem.text.clone(),
            Some((
                tr("Show"),
                &format!("overview-problem-{at}-show"),
                Action::Select {
                    name: format!("#{uid}"),
                },
            )),
            k,
        ));
    }
    let more = errors.len().saturating_sub(FIRST_PROBLEMS);
    if more > 0 || advisories > 0 {
        let says = if more > 0 {
            tr_n!(more, "{} more problem", "{} more problems")
        } else {
            tr_n!(
                advisories,
                "{} mod with a warning",
                "{} mods with a warning"
            )
        };
        lines = lines.child(said(
            "overview-more",
            says,
            Some((
                tr("All problems"),
                "overview-all-problems",
                Action::Inspect {
                    view: Inspector::Issues,
                },
            )),
            k,
        ));
    }
    if dirty {
        lines = lines.child(said(
            "overview-unsaved",
            tr!(
                "Not saved: {}",
                tr_n!(s.mods.changes(), "{} change", "{} changes")
            ),
            Some((tr("Save"), "overview-save", Action::Save)),
            k,
        ));
    }
    if playable && advisories == 0 {
        lines = lines.child(said(
            "overview-fine",
            tr(if s.game.is_some() {
                "No problems, and the list is saved."
            } else {
                "No problems."
            })
            .to_owned(),
            None,
            k,
        ));
    }
    card(
        "overview-verdict",
        &title_of(errors, advisories, dirty),
        None,
        lines,
        k,
    )
}

fn title_of(errors: &[crate::model::Problem], advisories: usize, dirty: bool) -> String {
    match (errors.is_empty() && !dirty, advisories) {
        (false, _) => tr("Before you play").to_owned(),
        (true, 0) => tr("Ready to play").to_owned(),
        // The count is in the line below, so it isn't said twice.
        (true, _) => tr("Playable, with warnings").to_owned(),
    }
}

fn review(s: &App, errors: &[crate::model::Problem], k: &Kit) -> Option<El> {
    let mut lines = col().w_full().gap(6.0);
    let mut any = false;
    let conflicts = errors.iter().filter(|p| p.kind == "incompatible").count();
    if conflicts > 0 {
        any = true;
        lines = lines.child(said(
            "overview-conflicts",
            tr!("Active incompatibilities: {}", conflicts),
            Some((
                tr("Show"),
                "overview-conflicts-show",
                Action::Inspect {
                    view: Inspector::Issues,
                },
            )),
            k,
        ));
    }
    let updates = s.mod_updates.remote.count();
    if updates > 0 {
        any = true;
        lines = lines.child(said(
            "overview-updates",
            tr!("Updates available: {}", updates),
            Some((tr("Show"), "overview-updates-show", Action::ModUpdatesOpen)),
            k,
        ));
    }
    let changed = crate::mod_updates::count(s);
    if changed > 0 {
        any = true;
        lines = lines.child(said(
            "overview-changed",
            tr_n!(
                changed,
                "{} mod changed since the game was last started",
                "{} mods changed since the game was last started"
            ),
            Some((tr("Show"), "overview-changed-show", Action::ChangedOpen)),
            k,
        ));
    }
    let replaced = crate::community::replaced(s).len();
    if replaced > 0 {
        any = true;
        lines = lines.child(said(
            "overview-replaced",
            tr_n!(
                replaced,
                "{} mod has a replacement",
                "{} mods have a replacement"
            ),
            Some((
                tr("Show"),
                "overview-replaced-show",
                Action::Inspect {
                    view: Inspector::Issues,
                },
            )),
            k,
        ));
    }
    any.then(|| card("overview-review", tr("To review"), None, lines, k))
}

fn kept(s: &App, k: &Kit) -> El {
    let notes = Side::ALL
        .into_iter()
        .flat_map(|side| s.mods.list(side).iter())
        .filter(|&&uid| s.note_of(uid).is_some())
        .count();
    let mut grid = col().key("overview-kept-grid").w_full().gap(6.0);
    for (key, label, value) in [
        ("overview-kept-lists", tr("Lists"), s.lists.kept.len()),
        ("overview-kept-notes", tr("Notes"), notes),
        ("overview-kept-saves", tr("Saves"), s.saves.len()),
    ] {
        grid = grid.child(
            row()
                .key(key)
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    text(label.to_owned())
                        .font(k.ty.small)
                        .color(k.c.text_muted)
                        .w(84.0),
                )
                .child(text(value.to_string()).font(k.ty.ui).color(k.c.text_base)),
        );
    }
    card("overview-kept", tr("Saved in RimHub"), None, grid, k)
}

/// The screen for installed mods that could not be read.
fn unread(why: &str, k: &Kit) -> El {
    col()
        .key("overview-unread")
        .role("alert")
        .label(tr("Mods could not be read"))
        .w_full()
        .grow(1.0)
        .center()
        .padding(24.0)
        .gap(10.0)
        .child(
            text(tr("Mods could not be read"))
                .font(k.ty.body_medium)
                .color(k.c.text_strong),
        )
        .child(
            text(why.to_owned())
                .key("overview-unread-why")
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .align(rune::Align::Center)
                .wrap(),
        )
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(
                    Button::new(tr("Choose the game folder…"))
                        .icon(&lucide::FOLDER)
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut App| act(s, Action::FirstRunShow { step: Some(0) }))
                        .build(k)
                        .key("overview-choose-game"),
                )
                .child(
                    Button::new(tr("Settings"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut App| act(s, Action::SettingsOpen))
                        .build(k)
                        .key("overview-unread-settings"),
                ),
        )
}
