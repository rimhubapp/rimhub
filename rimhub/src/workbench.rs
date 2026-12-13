//! The Mods workbench's own state and actions: customize mode, the inspector's views, issues,
//! Play, the navigation style, and the Logs screen's way back to a mod. Kept apart from `app.rs`
//! so that file stays about the load order itself.

use rimstack_core::base::translate::named;
use rune_kit::shell::DockLayout;
use serde::{Deserialize, Serialize};

use crate::app::{Action, App};
use crate::language::tr;
use crate::layout::{Panel, Screen};
use crate::model::{self, Side};
use crate::prefs::{ModColumn, ModRows, Nav, Prefs};
use crate::{tr, tr_n};

#[derive(Debug, PartialEq)]
pub struct CustomizeStart {
    layout: DockLayout<Panel>,
    nav: Nav,
    rows: ModRows,
    hidden_columns: Vec<ModColumn>,
    added_columns: Vec<ModColumn>,
}

impl CustomizeStart {
    fn new(layout: DockLayout<Panel>, prefs: &Prefs) -> Self {
        Self {
            layout,
            nav: prefs.nav,
            rows: prefs.mod_rows,
            hidden_columns: prefs.hidden_columns.clone(),
            added_columns: prefs.added_columns.clone(),
        }
    }
}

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
    Settings,
}

impl DetailsTab {
    pub const ALL: [DetailsTab; 4] = [
        DetailsTab::About,
        DetailsTab::Order,
        DetailsTab::Files,
        DetailsTab::Settings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DetailsTab::About => named("About"),
            DetailsTab::Order => named("Load order"),
            DetailsTab::Files => named("Files"),
            DetailsTab::Settings => named("Config"),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            DetailsTab::About => "about",
            DetailsTab::Order => "order",
            DetailsTab::Files => "files",
            DetailsTab::Settings => "settings",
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
        let hidden = self
            .settings
            .prefs
            .hides_advisories(&self.mods.current_game());
        (errors, if hidden { Vec::new() } else { advisories })
    }
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    Ok(match action {
        Action::Customize => {
            if s.customizing.is_some() {
                return Ok(tr("Already customizing the layout").into());
            }
            s.customizing = Some(CustomizeStart::new(s.layout.clone(), &s.settings.prefs));
            tr("Customizing: drag a title bar to move a panel, or pick a preset. Done keeps it, Escape puts it back").into()
        }
        Action::CustomizeDone => {
            s.customizing
                .take()
                .ok_or(tr("The layout isn't being customized"))?;
            s.layout_changed();
            tr("Layout kept").into()
        }
        Action::CustomizeCancel => {
            let was = s
                .customizing
                .take()
                .ok_or(tr("The layout isn't being customized"))?;
            s.layout = was.layout;
            let prefs = &mut s.settings.prefs;
            prefs.nav = was.nav;
            prefs.mod_rows = was.rows;
            prefs.hidden_columns = was.hidden_columns;
            prefs.added_columns = was.added_columns;
            s.settings.changed();
            s.layout_changed();
            tr("Layout put back as it was").into()
        }
        Action::StartupPage { page } => s.settings.set_startup_page(*page),
        Action::Navigation { nav } => s.settings.set_nav(*nav),
        Action::PatchHints { on } => {
            // A sort on show was worked out with the old setting: drop it rather than keep a
            // preview that no longer matches what Sort would do.
            if s.settings.prefs.patch_hints != *on
                && s.sort.take().is_some()
                && s.layout.contains(&Panel::Sort)
            {
                s.layout.remove(&Panel::Sort);
            }
            s.settings.prefs.patch_hints = *on;
            s.settings.changed();
            if *on {
                tr("Sort uses patch hints")
            } else {
                tr("Sort skips patch hints")
            }
            .into()
        }
        Action::ModRows { density } => {
            s.settings.prefs.mod_rows = *density;
            s.settings.changed();
            tr!("{} mod rows", tr(density.label()))
        }
        Action::ModColumn { column, on } => {
            s.settings.prefs.set_column(*column, *on);
            s.settings.changed();
            if *on {
                tr!("Showing column: {}", tr(column.label()))
            } else {
                tr!("Hiding column: {}", tr(column.label()))
            }
        }
        Action::WorkshopDestination { steam } => {
            s.settings.prefs.workshop_in_steam = *steam;
            s.settings.changed();
            if *steam {
                tr("Open Workshop pages in Steam").into()
            } else {
                tr("Open Workshop pages in the browser").into()
            }
        }
        Action::Inspect { view } => {
            if *view == Inspector::Hunt && s.hunt.is_none() {
                return Err(tr(
                    "There's no mod hunt under way: start one from the load order's ⋯ menu",
                )
                .into());
            }
            s.inspector = *view;
            match view {
                Inspector::Details => tr("Details of the selected mod").into(),
                Inspector::Hunt => tr("The mod hunt").into(),
                Inspector::Issues => {
                    let (errors, advisories) = s.issues();
                    tr!(
                        "{} and {} in the load order",
                        tr_n!(errors.len(), "{} error", "{} errors"),
                        tr_n!(advisories.len(), "{} advisory", "{} advisories")
                    )
                }
            }
        }
        Action::DetailsTab { tab } => {
            s.details_tab = *tab;
            s.inspector = Inspector::Details;
            tr!("Details: {}", tr(tab.label()))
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
                return Err(tr("Nothing in the load order needs a look").into());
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
            tr!("{} of {}: {}", at + 1, n, why)
        }
        Action::IgnoreAdvisories { on } => {
            let game = s.mods.current_game();
            if !on {
                s.settings.prefs.version_warnings_off = false;
            }
            s.settings.set_ignored_version(on.then(|| game.clone()));
            if *on {
                tr!(
                    "Mods that don't list RimWorld {} no longer show as advisories",
                    game
                )
            } else {
                tr!(
                    "Mods that don't list RimWorld {} show as advisories again",
                    game
                )
            }
        }
        Action::IssuesAdvisoriesToggle => {
            s.advisories_expanded = !s.advisories_expanded;
            if s.advisories_expanded {
                tr("Expanded version advisories").into()
            } else {
                tr("Collapsed version advisories").into()
            }
        }
        Action::CollapseAll { side, collapsed } => {
            s.mods.set_all_collapsed(*side, *collapsed);
            match (side, collapsed) {
                (Side::Active, true) => tr("Every category of the load order collapsed"),
                (Side::Active, false) => tr("Every category of the load order opened"),
                (Side::Inactive, true) => tr("Every category of the inactive mods collapsed"),
                (Side::Inactive, false) => tr("Every category of the inactive mods opened"),
            }
            .into()
        }
        Action::LogsShowInMods => {
            let name = s
                .logs
                .selected_group()
                .and_then(|g| g.mods.first().cloned())
                .ok_or(tr("Select an error group that points at a mod"))?;
            go_to_blamed(s, &name)?;
            tr!("Selected {}, which the error points at", name)
        }
        Action::LogsGoToMod { name } => {
            go_to_blamed(s, name)?;
            tr!("Selected {}", name)
        }
        Action::LogsCopyTrace => {
            let g = s
                .logs
                .selected_group()
                .ok_or(tr("Select an error group to copy its trace"))?;
            // RimStack's report: the error, how often, the game, the mods it points at and its
            // trace, so it can be pasted to a mod's author as it is. The log's own version and
            // build first; the game's when the log doesn't say.
            let version = s.logs.loaded.as_ref().and_then(|l| l.version.as_deref());
            let text = crate::logs::report(g, version, &s.mods.current_game());
            s.clipboard = Some(text);
            tr("Copied the error, its stack trace and the mod it points at").into()
        }
        _ => return Err(tr("Not a workbench action").into()),
    })
}

/// Selects `name` on the Mods screen, in Details.
fn go_to_blamed(s: &mut App, name: &str) -> Result<(), String> {
    let uid = s
        .find(name)
        .ok_or_else(|| tr!("{} isn't installed", name))?;
    s.show(Screen::Mods);
    s.inspector = Inspector::Details;
    crate::palette::go_to(s, uid)?;
    Ok(())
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
        a.apply(&Action::SortPreview).unwrap();
        assert_eq!(a.view(), View::Sort);
        assert_eq!(a.layout, width, "the load order keeps its width");
        a.apply(&Action::SortApply).unwrap();
        assert_eq!(a.view(), View::Details);
    }

    #[test]
    fn changing_patch_hints_drops_the_sort_on_show_and_is_kept() {
        let mut a = app();
        assert!(
            a.settings.prefs.patch_hints,
            "on by default, as in RimStack"
        );
        a.apply(&Action::SortPreview).unwrap();
        a.apply(&Action::PatchHints { on: true }).unwrap();
        assert!(a.sort.is_some(), "the same setting keeps the preview");
        a.apply(&Action::PatchHints { on: false }).unwrap();
        assert!(
            a.sort.is_none(),
            "a preview worked out with hints is dropped"
        );
        assert!(!a.layout.contains(&Panel::Sort));
        assert!(!a.settings.prefs.patch_hints);
    }

    #[test]
    fn mod_rows_and_workshop_destination_are_kept_and_used() {
        let mut a = app();
        a.apply(&Action::ModRows {
            density: crate::prefs::ModRows::Large,
        })
        .unwrap();
        assert_eq!(a.settings.prefs.mod_rows, crate::prefs::ModRows::Large);
        assert!(a.workshop_url("3100000002").starts_with("https://"));
        a.apply(&Action::WorkshopDestination { steam: true })
            .unwrap();
        assert_eq!(
            a.workshop_url("3100000002"),
            "steam://url/CommunityFilePage/3100000002"
        );

        for col in crate::prefs::ModColumn::ALL {
            assert_eq!(a.settings.prefs.shows_column(col), !col.starts_hidden());
        }
        a.apply(&Action::ModColumn {
            column: crate::prefs::ModColumn::Author,
            on: false,
        })
        .unwrap();
        a.apply(&Action::ModColumn {
            column: crate::prefs::ModColumn::Author,
            on: false,
        })
        .unwrap();
        assert!(
            !a.settings
                .prefs
                .shows_column(crate::prefs::ModColumn::Author)
        );
        assert_eq!(
            a.settings.prefs.hidden_columns,
            vec![crate::prefs::ModColumn::Author],
            "hiding twice does not duplicate the entry"
        );
        a.apply(&Action::ModColumn {
            column: crate::prefs::ModColumn::Author,
            on: true,
        })
        .unwrap();
        assert!(
            a.settings
                .prefs
                .shows_column(crate::prefs::ModColumn::Author)
        );
        assert!(a.settings.prefs.hidden_columns.is_empty());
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
    fn errors_are_blamed_on_mods_counted_by_mod_and_narrowed_to_one() {
        use crate::logs::View;
        let mut a = app();
        assert!(
            a.apply(&Action::LogsView { view: View::Mods }).is_err(),
            "no log yet"
        );
        a.apply(&Action::LogsGenerate { lines: 5_000 }).unwrap();
        let loaded = a.logs.loaded.clone().unwrap();
        // A trace's code first, else the package ID the first line names; never the name.
        let by_id = loaded
            .groups
            .iter()
            .find(|g| g.head.contains("madeup.") && g.trace.is_empty())
            .expect("the sample names a mod by its package ID");
        assert_eq!(by_id.mods.len(), 1, "{by_id:?}");
        assert!(
            loaded
                .groups
                .iter()
                .filter(|g| g.head.starts_with("Could not resolve"))
                .all(|g| g.mods.is_empty())
        );
        // Counted by mod: the ones pointing nowhere first, the rest by how often.
        a.apply(&Action::LogsView { view: View::Mods }).unwrap();
        assert_eq!(a.logs.view, View::Mods);
        let culprits = a.logs.culprits().to_vec();
        assert_eq!(culprits[0].name, None);
        assert!(culprits[1..].windows(2).all(|w| w[0].times >= w[1].times));
        let total: usize = culprits.iter().map(|c| c.times).sum();
        assert_eq!(total, loaded.groups.iter().map(|g| g.count).sum::<usize>());

        let top = culprits[1].clone();
        let name = top.name.clone().unwrap();
        a.apply(&Action::LogsOnlyMod {
            name: Some(name.clone()),
        })
        .unwrap();
        assert_eq!(a.logs.view, View::Errors, "picking a mod shows its errors");
        assert_eq!(a.logs.listed().len(), top.kinds);
        assert!(
            a.logs
                .listed()
                .iter()
                .all(|&at| loaded.groups[at].mods.first() == Some(&name))
        );
        a.apply(&Action::LogsOnlyMod { name: None }).unwrap();
        assert!(
            a.logs
                .listed()
                .iter()
                .all(|&at| loaded.groups[at].mods.is_empty())
        );
        assert!(
            a.apply(&Action::LogsOnlyMod {
                name: Some("Nobody At All".into())
            })
            .is_err()
        );
        a.apply(&Action::LogsEveryMod).unwrap();
        // Every group again, with look-alikes folded back under the first of their run.
        let folded: usize = a
            .logs
            .listed()
            .iter()
            .filter_map(|&at| a.logs.run(at))
            .map(|(more, _)| more)
            .sum();
        assert_eq!(a.logs.listed().len() + folded, loaded.groups.len());

        // The copied report names the mod, and the way to the mod lands on it.
        let at = loaded
            .groups
            .iter()
            .position(|g| g.mods.first() == Some(&name))
            .unwrap();
        a.apply(&Action::LogsSelectGroup { at }).unwrap();
        a.apply(&Action::LogsCopyTrace).unwrap();
        let copied = a.clipboard.take().unwrap();
        assert!(copied.contains(&format!("Likely mod: {name}")), "{copied}");
        a.apply(&Action::LogsGoToMod { name: name.clone() })
            .unwrap();
        assert_eq!(a.screen, Screen::Mods);
        assert_eq!(a.selected, a.find(&name));
        assert!(
            a.apply(&Action::LogsGoToMod {
                name: "Nobody At All".into()
            })
            .is_err()
        );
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
    fn play_asks_first_on_dependency_errors_and_play_force_bypasses() {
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
        assert!(a.play.open, "Play asks before it starts the game");
        assert_eq!(a.in_the_way().errors, 1);
        a.apply(&Action::Play).unwrap();
        assert!(!a.play.open, "pressing Play again puts the popup away");
        a.apply(&Action::Play).unwrap();
        a.apply(&Action::PlayProblems).unwrap();
        assert!(!a.play.open);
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
