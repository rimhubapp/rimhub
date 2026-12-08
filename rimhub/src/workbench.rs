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
    /// The mod hunt under way (Details when there's none).
    Hunt,
}

/// What the inspector is showing right now: a sort on show takes it over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Details,
    Issues,
    Sort,
    Hunt,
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
            (None, Inspector::Hunt) if self.hunt.is_some() => View::Hunt,
            (None, Inspector::Details | Inspector::Hunt) => View::Details,
        }
    }

    pub fn is_customizing(&self) -> bool {
        self.customizing.is_some()
    }

    /// The load order's errors (what breaks a game) and the advisories still on show.
    pub fn issues(&self) -> (Vec<model::Problem>, Vec<model::Problem>) {
        let (advisories, mut errors): (Vec<_>, Vec<_>) = self
            .mods
            .problems()
            .into_iter()
            .partition(model::Problem::is_advisory);
        errors.extend(self.deps().dep_problems(&self.mods));
        errors.extend(crate::yours::problems(self));
        let hidden =
            self.settings.prefs.ignored_version.as_deref() == Some(&self.mods.current_game());
        (errors, if hidden { Vec::new() } else { advisories })
    }

    /// Blocking errors that should put a badge on Play (never version advisories).
    pub fn play_blocker_count(&self) -> usize {
        self.issues().0.len()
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
            let (errors, _) = s.issues();
            if !errors.is_empty() {
                let count = errors.len();
                let first = errors[0].uid;
                s.show(Screen::Mods);
                s.inspector = Inspector::Issues;
                s.selected = Some(first);
                s.palette.reveal = s.mods.reveal(first);
                s.dep_prompt = Some(crate::deps::DepPrompt::PlayBlocked { count, first });
                return Ok(format!(
                    "{count} blocking issue{} before launch — review Issues or Launch anyway",
                    crate::ui::plural(count)
                ));
            }
            crate::play::launch(s)?
        }
        Action::PlayForce => {
            s.dep_prompt = None;
            crate::play::launch(s)?
        }
        Action::Navigation { nav } => s.settings.set_nav(*nav),
        Action::Inspect { view } => {
            if *view == Inspector::Hunt && s.hunt.is_none() {
                return Err(
                    "There's no mod hunt under way: start one from the load order's ⋯ menu".into(),
                );
            }
            s.inspector = *view;
            match view {
                Inspector::Details => "Details of the selected mod".into(),
                Inspector::Hunt => "The mod hunt".into(),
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
            if s.inspector == Inspector::Details {
                let open_order = {
                    let d = s.deps();
                    let deps = d.of(uid);
                    deps.has_blocker() || deps.has_order_warning()
                };
                if open_order {
                    s.details_tab = DetailsTab::Order;
                }
            }
            let why = list
                .iter()
                .find(|p| p.uid == uid)
                .map(|p| p.text.clone())
                .unwrap_or_default();
            format!("{} of {n}: {why}", at + 1)
        }
        Action::IgnoreAdvisories { on } => {
            let game = s.mods.current_game();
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

    #[test]
    fn activate_with_requirements_and_deactivate_with_dependents_are_atomic_undos() {
        let mut a = App::demo();
        let r = crate::deps::DemoRoles::for_mods(&a.mods).unwrap();
        let mut expected_deps = r.anchor_dependents.clone();
        expected_deps.push(r.dependent_first);
        let before_pos: Vec<(u32, usize)> = std::iter::once(r.anchor_lib)
            .chain(expected_deps.iter().copied())
            .map(|u| (u, a.mods.place(u).unwrap().1))
            .collect();

        // Decision #2: quick toggle activates target and prompts for 2 inactive requirements.
        a.apply(&Action::Toggle {
            name: format!("#{}", r.inact_chain_top),
        })
        .unwrap();
        assert_eq!(
            a.mods.place(r.inact_chain_top).map(|(s, _)| s),
            Some(Side::Active)
        );
        assert_eq!(
            a.mods.place(r.inact_chain_mid).map(|(s, _)| s),
            Some(Side::Inactive)
        );
        assert!(matches!(
            a.dep_prompt,
            Some(crate::deps::DepPrompt::NeedsInactive { target, .. }) if target == r.inact_chain_top
        ));

        // Accepting "+ Activate 2 needed" pulls both in and coalesces into 1 Undo.
        a.apply(&Action::ActivateWithRequirements {
            name: format!("#{}", r.inact_chain_top),
        })
        .unwrap();
        let p_base = a.mods.place(r.inact_chain_base).unwrap();
        let p_mid = a.mods.place(r.inact_chain_mid).unwrap();
        let p_top = a.mods.place(r.inact_chain_top).unwrap();
        assert_eq!(p_base.0, Side::Active);
        assert_eq!(p_mid.0, Side::Active);
        assert_eq!(p_top.0, Side::Active);
        assert!(p_base.1 < p_mid.1 && p_mid.1 < p_top.1, "topological order");
        assert!(a.dep_prompt.is_none());

        a.apply(&Action::Undo).unwrap();
        assert_eq!(
            a.mods.place(r.inact_chain_top).map(|(s, _)| s),
            Some(Side::Inactive)
        );
        assert_eq!(
            a.mods.place(r.inact_chain_mid).map(|(s, _)| s),
            Some(Side::Inactive)
        );
        assert_eq!(
            a.mods.place(r.inact_chain_base).map(|(s, _)| s),
            Some(Side::Inactive)
        );
        assert_eq!(a.mods.changes(), 0);

        a.apply(&Action::Redo).unwrap();
        assert_eq!(
            a.mods.place(r.inact_chain_top).map(|(s, _)| s),
            Some(Side::Active)
        );
        assert_eq!(
            a.mods.place(r.inact_chain_mid).map(|(s, _)| s),
            Some(Side::Active)
        );
        assert_eq!(
            a.mods.place(r.inact_chain_base).map(|(s, _)| s),
            Some(Side::Active)
        );
        a.apply(&Action::Undo).unwrap();

        // Decision #3: deactivating a mod with active dependents sets guard without mutating list.
        a.apply(&Action::Deactivate {
            name: format!("#{}", r.anchor_lib),
        })
        .unwrap();
        assert_eq!(
            a.mods.place(r.anchor_lib).map(|(s, _)| s),
            Some(Side::Active)
        );
        assert!(matches!(
            a.dep_prompt,
            Some(crate::deps::DepPrompt::GuardDeactivate { target, ref dependents })
                if target == r.anchor_lib && dependents == &expected_deps
        ));

        a.apply(&Action::DeactivateWithDependents {
            name: format!("#{}", r.anchor_lib),
        })
        .unwrap();
        for (u, _) in &before_pos {
            assert_eq!(a.mods.place(*u).map(|(s, _)| s), Some(Side::Inactive));
        }

        a.apply(&Action::Undo).unwrap();
        for (u, pos) in &before_pos {
            assert_eq!(a.mods.place(*u), Some((Side::Active, *pos)));
        }
    }

    #[test]
    fn play_blocks_on_dependency_errors_and_play_force_bypasses() {
        use rimstack_core::mods::library::{Installed, Library};
        use rimstack_core::mods::list::Category;
        use rimstack_core::rimworld::about::About;
        use rimstack_core::rimworld::paths::Source;
        use std::path::PathBuf;

        let mut about = About {
            package_id: "author.broken".into(),
            name: Some("Broken Mod".into()),
            ..About::default()
        };
        about.dependencies.base = vec!["brrainz.harmony".into()];
        let inst = Installed {
            path: PathBuf::from("/mods/Broken"),
            source: Source::Workshop,
            folder: "Broken".into(),
            about: Ok(about),
            kinds: Default::default(),
            code: Default::default(),
            preview: None,
            git: false,
            created: None,
            leftover: false,
        };
        let mut m = demo::generate(1).pop().unwrap();
        m.id = "author.broken".into();
        m.name = "Broken Mod".into();
        m.category = Category::Content;
        let mut lib = Library::default();
        lib.installed = vec![inst];
        lib.game_version = "1.6".into();
        let mid = lib.ids().next().unwrap().0;
        m.installed = Some(mid);
        lib.active = vec![m.clone()];

        let mut a = App::with(crate::model::Mods::new(vec![m], Vec::new()), "installed");
        a.game = Some(crate::game::Game::at(PathBuf::from("ModsConfig.xml"), lib));

        a.apply(&Action::Play).unwrap();
        assert!(a.notice.contains("blocking issue"), "{}", a.notice);
        assert_eq!(a.inspector, Inspector::Issues);
        assert_eq!(a.selected, Some(0));
        assert!(matches!(
            a.dep_prompt,
            Some(crate::deps::DepPrompt::PlayBlocked { count: 1, first: 0 })
        ));

        let why = a.apply(&Action::PlayForce).unwrap_err();
        assert!(why.contains("live window"), "{why}");
        assert!(a.dep_prompt.is_none());
    }
}
