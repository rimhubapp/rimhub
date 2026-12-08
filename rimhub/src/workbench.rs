//! The Mods workbench's own state and actions: customize mode, the inspector's views, issues,
//! Play, the navigation style, and the Logs screen's way back to a mod. Kept apart from `app.rs`
//! so that file stays about the load order itself.

use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::layout::Screen;
use crate::model::{self, Side};

/// What the right-hand inspector shows when no sort is on show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Inspector {
    #[default]
    Details,
    Issues,
}

/// What the inspector is showing right now: a sort on show takes it over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Details,
    Issues,
    Sort,
}

/// The Details view's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailsTab {
    #[default]
    About,
    Order,
    Files,
}

impl DetailsTab {
    pub const ALL: [DetailsTab; 3] = [DetailsTab::About, DetailsTab::Order, DetailsTab::Files];

    pub fn label(self) -> &'static str {
        match self {
            DetailsTab::About => "About",
            DetailsTab::Order => "Load order",
            DetailsTab::Files => "Files",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            DetailsTab::About => "about",
            DetailsTab::Order => "order",
            DetailsTab::Files => "files",
        }
    }
}

impl App {
    pub fn view(&self) -> View {
        match (&self.sort, self.inspector) {
            (Some(_), _) => View::Sort,
            (None, Inspector::Issues) => View::Issues,
            (None, Inspector::Details) => View::Details,
        }
    }

    pub fn is_customizing(&self) -> bool {
        self.customizing.is_some()
    }

    /// The load order's errors (what breaks a game) and the advisories still on show.
    pub fn issues(&self) -> (Vec<model::Problem>, Vec<model::Problem>) {
        let (advisories, errors): (Vec<_>, Vec<_>) = self
            .mods
            .problems()
            .into_iter()
            .partition(model::Problem::is_advisory);
        let hidden = self.settings.prefs.ignored_version.as_deref() == Some(&model::current_game());
        (errors, if hidden { Vec::new() } else { advisories })
    }
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    Ok(match action {
        Action::Customize => {
            if s.customizing.is_some() {
                return Ok("Already customizing the layout".into());
            }
            s.customizing = Some(s.layout.clone());
            "Customizing: drag a title bar to move a panel, or pick a preset. Done keeps it, Escape puts it back".into()
        }
        Action::CustomizeDone => {
            s.customizing
                .take()
                .ok_or("The layout isn't being customized")?;
            s.layout_changed();
            "Layout kept".into()
        }
        Action::CustomizeCancel => {
            let was = s
                .customizing
                .take()
                .ok_or("The layout isn't being customized")?;
            s.layout = was;
            s.layout_changed();
            "Layout put back as it was".into()
        }
        Action::Play => {
            if s.game.is_none() {
                return Err(
                    "These are made-up mods, so there's no RimWorld to start: run RimHub with --installed to play"
                        .into(),
                );
            }
            crate::play::launch(s)?
        }
        Action::Navigation { nav } => s.settings.set_nav(*nav),
        Action::Inspect { view } => {
            s.inspector = *view;
            match view {
                Inspector::Details => "Details of the selected mod".into(),
                Inspector::Issues => {
                    let (errors, advisories) = s.issues();
                    format!(
                        "{} error{} and {} advisor{} in the load order",
                        errors.len(),
                        crate::ui::plural(errors.len()),
                        advisories.len(),
                        if advisories.len() == 1 { "y" } else { "ies" }
                    )
                }
            }
        }
        Action::DetailsTab { tab } => {
            s.details_tab = *tab;
            s.inspector = Inspector::Details;
            format!("Details: {}", tab.label())
        }
        Action::IssueStep { by } => {
            let (errors, advisories) = s.issues();
            let list = if errors.is_empty() {
                advisories
            } else {
                errors
            };
            let mut uids: Vec<u32> = list.iter().map(|p| p.uid).collect();
            uids.dedup();
            if uids.is_empty() {
                return Err("Nothing in the load order needs a look".into());
            }
            let n = uids.len() as isize;
            let at = s
                .selected
                .and_then(|u| uids.iter().position(|x| *x == u))
                .map_or(if *by < 0 { n - 1 } else { 0 }, |at| {
                    (at as isize + by).rem_euclid(n)
                });
            let uid = uids[at as usize];
            crate::palette::go_to(s, uid)?;
            let why = list
                .iter()
                .find(|p| p.uid == uid)
                .map(|p| p.text.clone())
                .unwrap_or_default();
            format!("{} of {n}: {why}", at + 1)
        }
        Action::IgnoreAdvisories { on } => {
            let game = model::current_game();
            s.settings.set_ignored_version(on.then(|| game.clone()));
            if *on {
                format!("Mods that don't list RimWorld {game} no longer show as advisories")
            } else {
                format!("Mods that don't list RimWorld {game} show as advisories again")
            }
        }
        Action::IssuesAdvisoriesToggle => {
            s.advisories_expanded = !s.advisories_expanded;
            if s.advisories_expanded {
                "Expanded version advisories".into()
            } else {
                "Collapsed version advisories".into()
            }
        }
        Action::CollapseAll { side, collapsed } => {
            s.mods.set_all_collapsed(*side, *collapsed);
            let what = match side {
                Side::Active => "load order",
                Side::Inactive => "inactive mods",
            };
            match collapsed {
                true => format!("Every category of the {what} collapsed"),
                false => format!("Every category of the {what} opened"),
            }
        }
        Action::LogsShowInMods => {
            let name = s
                .logs
                .selected_group()
                .and_then(|g| g.mods.first().cloned())
                .ok_or("Select an error group that points at a mod")?;
            let uid = s
                .find(&name)
                .ok_or_else(|| format!("{name} isn't installed"))?;
            s.show(Screen::Mods);
            s.inspector = Inspector::Details;
            crate::palette::go_to(s, uid)?;
            format!("Selected {name}, which the error's stack trace points at")
        }
        Action::LogsCopyTrace => {
            let g = s
                .logs
                .selected_group()
                .ok_or("Select an error group to copy its trace")?;
            let text = std::iter::once(g.head.clone())
                .chain(g.trace.iter().cloned())
                .collect::<Vec<_>>()
                .join("\n");
            s.clipboard = Some(text);
            "Copied the error and its stack trace".into()
        }
        _ => return Err("Not a workbench action".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Panel, Preset};
    use rimstack_core::mods::demo;

    fn app() -> App {
        App::demo()
    }

    #[test]
    fn customize_cancel_puts_the_layout_back_and_done_keeps_it() {
        let mut a = app();
        let before = a.layout.clone();
        a.apply(&Action::Customize).unwrap();
        assert!(a.is_customizing());
        a.apply(&Action::Close {
            panel: Panel::Inactive,
        })
        .unwrap();
        a.apply(&Action::CustomizeCancel).unwrap();
        assert_eq!(a.layout, before, "Cancel restores");
        assert!(!a.is_customizing());
        a.apply(&Action::Customize).unwrap();
        a.apply(&Action::Preset {
            preset: Preset::Mirrored,
        })
        .unwrap();
        a.apply(&Action::CustomizeDone).unwrap();
        assert_eq!(a.layout, Preset::Mirrored.layout(), "Done keeps");
        assert!(a.apply(&Action::CustomizeDone).is_err());
    }

    #[test]
    fn play_refuses_politely_for_made_up_mods() {
        let mut a = app();
        let why = a.apply(&Action::Play).unwrap_err();
        assert!(why.contains("made-up"), "{why}");
    }

    #[test]
    fn sorting_takes_over_the_inspector_and_keeping_it_goes_back_to_details() {
        let mut a = app();
        let last = *a.mods.list(Side::Active).last().unwrap();
        let first = a.mods.list(Side::Active)[0];
        a.apply(&Action::MoveBefore {
            name: format!("#{last}"),
            before: format!("#{first}"),
        })
        .unwrap();
        let width = a.layout.clone();
        a.apply(&Action::Sort).unwrap();
        assert_eq!(a.view(), View::Sort);
        assert_eq!(a.layout, width, "the load order keeps its width");
        a.apply(&Action::SortApply).unwrap();
        assert_eq!(a.view(), View::Details);
    }

    #[test]
    fn issue_steps_walk_the_errors_and_advisories_can_be_ignored_for_this_version() {
        let mut a = App::with(
            crate::model::Mods::new(demo::generate(60), demo::generate(10)),
            "test",
        );
        a.selected = None;
        let (errors, advisories) = a.issues();
        assert!(
            !advisories.is_empty(),
            "made-up mods list old game versions"
        );
        a.apply(&Action::IssueStep { by: 1 }).unwrap();
        let first = a.selected.unwrap();
        let wanted = errors.first().or(advisories.first()).unwrap().uid;
        assert_eq!(first, wanted);
        a.apply(&Action::IssueStep { by: -1 }).unwrap();
        a.apply(&Action::IssueStep { by: 1 }).unwrap();
        assert_eq!(a.selected, Some(first), "back and forth lands where it was");
        a.apply(&Action::IgnoreAdvisories { on: true }).unwrap();
        assert!(a.issues().1.is_empty());
        a.apply(&Action::IgnoreAdvisories { on: false }).unwrap();
        assert_eq!(a.issues().1.len(), advisories.len());
    }

    #[test]
    fn show_in_mods_goes_from_an_error_group_to_its_mod() {
        let mut a = app();
        assert!(a.apply(&Action::LogsShowInMods).is_err());
        a.apply(&Action::LogsGenerate { lines: 5_000 }).unwrap();
        let at = a
            .logs
            .loaded
            .as_ref()
            .unwrap()
            .groups
            .iter()
            .position(|g| !g.mods.is_empty())
            .unwrap();
        a.apply(&Action::LogsSelectGroup { at }).unwrap();
        let name = a.logs.selected_group().unwrap().mods[0].clone();
        a.apply(&Action::LogsCopyTrace).unwrap();
        assert!(a.clipboard.take().unwrap().contains('\n'));
        a.apply(&Action::LogsShowInMods).unwrap();
        assert_eq!(a.screen, Screen::Mods);
        assert_eq!(a.selected, a.find(&name));
    }
}
