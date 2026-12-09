//! The command palette: every action that makes sense right now, plus "go to mod", found by
//! typing. Entries are built from `Action`s each time, so the palette stays in step with what
//! the toolbar and panels can do and never offers something that would only refuse.

use rune::TextEdit;
use rune_kit::headless::score_combobox_match;

use crate::app::{Action, App};
use crate::language::tr;
use crate::layout::{Panel, Preset};
use crate::model::Side;
use crate::tr;

/// Mods shown for a query at most: past that, typing more narrows it down faster than scrolling.
const MODS_SHOWN: usize = 30;
/// Commands rank above mods whose names match as well: "sort" means Sort, not a mod called that.
const COMMAND_BONUS: i32 = 30;

#[derive(Default)]
pub struct State {
    pub open: bool,
    pub query: TextEdit,
    /// The highlighted entry among the current matches.
    pub at: usize,
    /// Where the last "go to mod" landed, for the window to scroll there.
    pub reveal: Option<(Side, usize)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    Act(Action),
    GoTo(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub group: &'static str,
    pub label: String,
    /// Keycaps, with "Mod" for Ctrl (⌘ on macOS).
    pub keys: &'static [&'static str],
    pub run: Run,
}

fn entry(
    group: &'static str,
    label: impl Into<String>,
    keys: &'static [&'static str],
    a: Action,
) -> Entry {
    Entry {
        group,
        label: label.into(),
        keys,
        run: Run::Act(a),
    }
}

/// Ctrl+1..9 by tab position; enough for every tab there is or will be.
const SCREEN_KEYS: [&[&str]; 9] = [
    &["Mod", "1"],
    &["Mod", "2"],
    &["Mod", "3"],
    &["Mod", "4"],
    &["Mod", "5"],
    &["Mod", "6"],
    &["Mod", "7"],
    &["Mod", "8"],
    &["Mod", "9"],
];

/// The commands that make sense now, in the order an empty palette lists them.
pub fn commands(s: &App) -> Vec<Entry> {
    let mut out = Vec::new();
    let order = "Load order";
    out.push(entry("Game", "Play RimWorld", &[], Action::Play));
    let changes = s.mods.changes();
    if s.sort.is_some() {
        out.push(entry(order, "Keep the sort", &[], Action::SortApply));
        out.push(entry(order, "Cancel the sort", &[], Action::SortCancel));
    } else {
        out.push(entry(order, "Sort the load order", &[], Action::Sort));
    }
    if changes > 0 && s.game.is_some() && !s.is_saving() {
        out.push(entry(
            order,
            "Save the load order",
            &["Mod", "S"],
            Action::Save,
        ));
    }
    if changes > 0 {
        out.push(entry(
            order,
            "Revert to the saved load order",
            &[],
            Action::Revert,
        ));
    }
    if s.mods.can_undo() {
        out.push(entry(order, "Undo", &["Mod", "Z"], Action::Undo));
    }
    if s.mods.can_redo() {
        out.push(entry(order, "Redo", &["Mod", "Shift", "Z"], Action::Redo));
    }
    if !s.mods.filter().is_empty() {
        let text = String::new();
        out.push(entry(order, "Clear filter", &[], Action::Filter { text }));
    }
    let (errors, advisories) = s.issues();
    if !errors.is_empty() || !advisories.is_empty() {
        let view = crate::workbench::Inspector::Issues;
        out.push(entry(order, "Show issues", &[], Action::Inspect { view }));
        out.push(entry(order, "Next issue", &[], Action::IssueStep { by: 1 }));
    }
    match &s.hunt {
        None if !s.mods.list(Side::Active).is_empty() => {
            out.push(entry(order, "Find the broken mod", &[], Action::HuntStart));
        }
        None => {}
        Some(h) => {
            if s.view() != crate::workbench::View::Hunt {
                let view = crate::workbench::Inspector::Hunt;
                out.push(entry(
                    order,
                    "Show the mod hunt",
                    &[],
                    Action::Inspect { view },
                ));
            }
            if h.asking() {
                let (broken, works) = (
                    Action::HuntAnswer { works: false },
                    Action::HuntAnswer { works: true },
                );
                out.push(entry(order, "Mod hunt: still broken", &[], broken));
                out.push(entry(order, "Mod hunt: works now", &[], works));
            }
            if h.found().is_some() {
                let label = "Mod hunt: my list without the mod found";
                out.push(entry(order, label, &[], Action::HuntDropFound));
            }
            let label = "Stop the mod hunt and put the list back";
            out.push(entry(order, label, &[], Action::HuntCancel));
        }
    }
    let all_needed = s.deps().all_needed_inactive(&s.mods);
    if !all_needed.is_empty() {
        let n = all_needed.len();
        out.push(entry(
            order,
            format!("Activate all {n} needed mods"),
            &[],
            Action::ActivateAllNeeded,
        ));
    }
    if matches!(
        s.dep_prompt,
        Some(crate::deps::DepPrompt::PlayBlocked { .. })
    ) {
        out.push(entry(
            "Game",
            "Launch RimWorld anyway",
            &[],
            Action::PlayForce,
        ));
    }
    if !advisories.is_empty() {
        let label = format!(
            "Ignore mods that don't list RimWorld {}",
            s.mods.current_game()
        );
        out.push(entry(
            order,
            label,
            &[],
            Action::IgnoreAdvisories { on: true },
        ));
    }
    if let Some((uid, m)) = s.selected.and_then(|u| s.mods.get(u).map(|m| (u, m))) {
        let name = &m.name;
        let active = s
            .mods
            .place(uid)
            .is_some_and(|(side, _)| side == Side::Active);
        let label = match active {
            true => format!("Remove {name} from the load order"),
            false => format!("Add {name} to the load order"),
        };
        out.push(entry(
            "Selected mod",
            label,
            &["Enter"],
            Action::Toggle {
                name: format!("#{uid}"),
            },
        ));
        let (pull_in, has_auto_fix, breaking_deps) = {
            let g = s.deps();
            let d = g.of(uid);
            (
                d.inactive_pull_in.len(),
                d.has_auto_fix(),
                if active {
                    g.breaking_active_dependents(&s.mods, uid).len()
                } else {
                    0
                },
            )
        };
        if !active && pull_in > 0 {
            out.push(entry(
                "Selected mod",
                format!(
                    "Activate {name} with {pull_in} requirement{}",
                    crate::ui::plural(pull_in)
                ),
                &["Shift", "Enter"],
                Action::ActivateWithRequirements {
                    name: format!("#{uid}"),
                },
            ));
        }
        if active && breaking_deps > 0 {
            out.push(entry(
                "Selected mod",
                format!(
                    "Deactivate {name} and {breaking_deps} dependent{}",
                    crate::ui::plural(breaking_deps)
                ),
                &[],
                Action::DeactivateWithDependents {
                    name: format!("#{uid}"),
                },
            ));
        }
        if has_auto_fix {
            out.push(entry(
                "Selected mod",
                format!("Fix issues for {name}"),
                &[],
                Action::FixModIssues {
                    name: format!("#{uid}"),
                },
            ));
        }
        if s.details_tab != crate::workbench::DetailsTab::Order
            || s.inspector != crate::workbench::Inspector::Details
        {
            out.push(entry(
                "Selected mod",
                format!("Show {name} in Load order tab"),
                &["Alt", "L"],
                Action::DetailsTab {
                    tab: crate::workbench::DetailsTab::Order,
                },
            ));
        }
        if active {
            // By `#uid`, which two mods with one name can't mix up.
            for (by, label) in [(-1, "earlier"), (1, "later")] {
                let name = format!("#{uid}");
                out.push(entry(
                    "Selected mod",
                    format!("Load {} {label}", m.name),
                    &[],
                    Action::Nudge { name, by },
                ));
            }
        }
    }
    out.extend(crate::copies::palette(s));
    if s.layout.contains(&Panel::Swipe) && s.swipe_next().is_some() {
        out.push(entry(
            "Mod Swipe",
            "Skip this mod",
            &["←"],
            Action::SwipeSkip,
        ));
        out.push(entry("Mod Swipe", "Add this mod", &["→"], Action::SwipeAdd));
    }
    if !s.skipped.is_empty() {
        out.push(entry(
            "Mod Swipe",
            "Start Mod Swipe over",
            &[],
            Action::SwipeRestart,
        ));
    }
    for (n, screen) in crate::layout::Screen::TABS.into_iter().enumerate() {
        if screen != s.screen {
            out.push(entry(
                "Go to",
                screen.title(),
                SCREEN_KEYS.get(n).copied().unwrap_or(&[]),
                Action::Screen { screen },
            ));
        }
    }
    if s.screen != crate::layout::Screen::Settings {
        out.push(entry("Go to", "Settings", &[], Action::SettingsOpen));
    }
    // The first run's steps again, to choose the game's folders or look again.
    out.push(entry(
        "Go to",
        "Setup: game folders and first-run choices",
        &[],
        Action::FirstRunShow { step: Some(0) },
    ));
    let layout = "Layout";
    if s.is_customizing() {
        out.push(entry(
            layout,
            "Done customizing",
            &[],
            Action::CustomizeDone,
        ));
        out.push(entry(
            layout,
            "Cancel customizing",
            &["Esc"],
            Action::CustomizeCancel,
        ));
    } else {
        out.push(entry(
            layout,
            "Customize the layout",
            &[],
            Action::Customize,
        ));
    }
    out.push(entry(
        layout,
        "Copy setup code (share this layout)",
        &[],
        Action::SetupExport {
            name: None,
            include_theme: true,
        },
    ));
    if s.setup_before.is_some() {
        out.push(entry(layout, "Undo imported setup", &[], Action::SetupUndo));
    }
    for preset in Preset::ALL {
        let label = format!("{} layout", preset.label());
        out.push(entry(layout, label, &[], Action::Preset { preset }));
    }
    for nav in crate::prefs::Nav::ALL {
        if nav != s.settings.prefs.nav {
            let label = format!("Navigation: {}", nav.label().to_lowercase());
            out.push(entry(layout, label, &[], Action::Navigation { nav }));
        }
    }
    // Rearranging single panels is what customizing is for, so only then are they offered.
    if s.is_customizing() {
        if Panel::ALL.iter().any(|p| s.layout.is_maximized(p)) {
            out.push(entry(layout, "Restore the layout", &[], Action::Restore));
        }
        for panel in Panel::ALL
            .into_iter()
            .filter(|p| !matches!(p, Panel::Sort | Panel::Settings))
        {
            let title = panel.title();
            if !s.layout.contains(&panel) {
                out.push(entry(
                    "Panels",
                    format!("Dock {title} here"),
                    &[],
                    Action::Open { panel },
                ));
                continue;
            }
            out.push(entry(
                "Panels",
                format!("Close {title}"),
                &[],
                Action::Close { panel },
            ));
            if !s.layout.is_maximized(&panel) {
                let label = format!("Fill the window with {title}");
                out.push(entry("Panels", label, &[], Action::Maximize { panel }));
            }
        }
    }
    let name = None;
    out.push(entry(
        "Lists",
        "Copy the load order as text",
        &[],
        Action::ListExport { name },
    ));
    for k in &s.lists.kept {
        let name = k.name.clone();
        out.push(entry(
            "Lists",
            format!("Load list: {name}"),
            &[],
            Action::ListLoad { name: name.clone() },
        ));
        let copy = Action::ListExport {
            name: Some(name.clone()),
        };
        out.push(entry(
            "Lists",
            format!("Copy list as text: {name}"),
            &[],
            copy,
        ));
        if k.from == crate::lists::Origin::RimHub {
            out.push(entry(
                "Lists",
                format!("Delete list: {name}"),
                &[],
                Action::ListDelete { name },
            ));
        }
    }
    out
}

/// What `query` finds, best first: a mod named exactly that, then commands and other mods by
/// how well they match, and last a "save as list" for the words typed. Creating a list is never
/// what a mod's name means.
pub fn matches(s: &App, query: &str) -> Vec<Entry> {
    let q = query.trim().to_lowercase();
    let all = commands(s);
    if q.is_empty() {
        return all;
    }
    let score = |text: &str| score_combobox_match(&q, text);
    let language = crate::language::effective(s.settings.prefs.language.as_deref());
    let mut found: Vec<(i32, Entry)> = all
        .into_iter()
        .filter_map(|e| {
            let label = language.word(&e.label);
            let group = language.word(e.group);
            let best = score(&e.label)
                .max(score(&format!("{} {}", e.group, e.label)).map(|s| s - 4))
                .max(score(label))
                .max(score(&format!("{group} {label}")).map(|s| s - 4))?;
            Some((best + COMMAND_BONUS, e))
        })
        .collect();
    let mut mods: Vec<(i32, Entry)> = Side::ALL
        .into_iter()
        .flat_map(|side| s.mods.list(side).iter().map(move |&u| (side, u)))
        .filter_map(|(side, uid)| {
            let m = s.mods.get(uid)?;
            // A name typed whole outranks every command.
            let found = match m.name.to_lowercase() == q {
                true => i32::MAX / 2,
                false => score(&m.name)?,
            };
            let group = match side {
                Side::Active => "Go to mod in the load order",
                Side::Inactive => "Go to inactive mod",
            };
            Some((
                found,
                Entry {
                    group,
                    label: m.name.clone(),
                    keys: &[],
                    run: Run::GoTo(uid),
                },
            ))
        })
        .collect();
    mods.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    mods.truncate(MODS_SHOWN);
    found.extend(mods);
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let mut out: Vec<Entry> = found.into_iter().map(|(_, e)| e).collect();
    let name = query.trim().to_string();
    out.push(entry(
        "Lists",
        format!("Save the load order as list \u{201c}{name}\u{201d}"),
        &[],
        Action::ListSave { name },
    ));
    out
}

/// Handles the palette's actions for `App::run`.
pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::PaletteOpen { query } => {
            let query = query.clone().unwrap_or_default();
            let mut edit = TextEdit::new(query.as_str());
            edit.focused = true;
            s.palette = State {
                open: true,
                query: edit,
                ..State::default()
            };
            Ok(tr("Type to find a command or a mod; Enter runs it").into())
        }
        Action::PaletteClose => {
            s.palette.open = false;
            Ok(String::new())
        }
        Action::PaletteRun { query, at } => {
            let found = matches(s, query);
            let picked = found
                .get(at.unwrap_or(0))
                .cloned()
                .ok_or_else(|| tr!("Nothing in the palette matches {}", format!("{query:?}")))?;
            s.palette.open = false;
            match picked.run {
                Run::Act(a) => {
                    s.apply(&a)?;
                    Ok(s.notice.clone())
                }
                Run::GoTo(uid) => go_to(s, uid),
            }
        }
        _ => Err(tr("Not a palette action").into()),
    }
}

/// Selects `uid` and makes its row show: its heading opened, the filter cleared if it hides it,
/// and its list's panel opened if it's closed.
pub fn go_to(s: &mut App, uid: u32) -> Result<String, String> {
    let name = s.mods.get(uid).map(|m| m.name.clone()).unwrap_or_default();
    s.selected = Some(uid);
    let mut place = s.mods.reveal(uid);
    if place.is_none() {
        s.apply(&Action::Filter {
            text: String::new(),
        })?;
        place = s.mods.reveal(uid);
    }
    if let Some((side, _)) = place {
        let panel = match side {
            Side::Active => Panel::Active,
            Side::Inactive => Panel::Inactive,
        };
        if !s.layout.contains(&panel) {
            s.apply(&Action::Open { panel })?;
        }
    }
    s.palette.reveal = place;
    Ok(tr!("Selected {}", name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_toolbar_and_panel_action_is_in_the_palette() {
        let mut a = App::demo();
        let name = a
            .mods
            .get(a.mods.list(Side::Inactive)[0])
            .unwrap()
            .name
            .clone();
        a.apply(&Action::Activate { name }).unwrap();
        a.apply(&Action::Open {
            panel: Panel::Swipe,
        })
        .unwrap();
        a.apply(&Action::ListSave {
            name: "Mine".into(),
        })
        .unwrap();
        let all: Vec<Action> = commands(&a)
            .into_iter()
            .filter_map(|e| match e.run {
                Run::Act(a) => Some(a),
                Run::GoTo(_) => None,
            })
            .collect();
        let has = |want: &Action| all.contains(want);
        for want in [
            Action::Play,
            Action::Sort,
            Action::Revert,
            Action::Undo,
            Action::Customize,
            Action::Navigation {
                nav: crate::prefs::Nav::Tabs,
            },
            Action::SwipeSkip,
            Action::SwipeAdd,
            Action::ListExport { name: None },
            Action::ListLoad {
                name: "Mine".into(),
            },
            Action::ListDelete {
                name: "Mine".into(),
            },
        ] {
            assert!(has(&want), "{want:?} is offered");
        }
        a.apply(&Action::Customize).unwrap();
        let custom: Vec<Action> = commands(&a)
            .into_iter()
            .filter_map(|e| match e.run {
                Run::Act(a) => Some(a),
                Run::GoTo(_) => None,
            })
            .collect();
        for want in [
            Action::CustomizeDone,
            Action::CustomizeCancel,
            Action::Close {
                panel: Panel::Details,
            },
            Action::Maximize {
                panel: Panel::Active,
            },
            Action::Open {
                panel: Panel::Overview,
            },
        ] {
            assert!(
                custom.contains(&want),
                "{want:?} is offered while customizing"
            );
        }
        for preset in Preset::ALL {
            assert!(has(&Action::Preset { preset }));
        }
        assert!(
            !has(&Action::Save),
            "made-up mods can't be saved, so it isn't offered"
        );
        assert!(!has(&Action::Redo), "nothing to redo");
    }

    #[test]
    fn typing_finds_a_command_first_and_running_it_closes_the_palette() {
        let mut a = App::demo();
        a.apply(&Action::PaletteOpen { query: None }).unwrap();
        assert!(a.palette.open);
        let found = matches(&a, "focus");
        assert_eq!(found[0].label, "Focus layout");
        a.apply(&Action::PaletteRun {
            query: "focus".into(),
            at: None,
        })
        .unwrap();
        assert!(!a.palette.open);
        assert_eq!(a.layout, Preset::Focus.layout());
        assert!(
            a.apply(&Action::PaletteRun {
                query: "zzzzqqq".into(),
                at: Some(3)
            })
            .is_err()
        );
    }

    #[test]
    fn go_to_mod_selects_it_and_shows_its_row_whatever_hides_it() {
        let mut a = App::demo();
        let uid = a.mods.list(Side::Inactive)[700];
        let name = a.mods.get(uid).unwrap().name.clone();
        let category = a.mods.get(uid).unwrap().category;
        a.apply(&Action::Filter {
            text: "zzzz nothing".into(),
        })
        .unwrap();
        a.mods.toggle_category(Side::Inactive, category);
        let found = matches(&a, &name);
        let at = found
            .iter()
            .position(|e| e.run == Run::GoTo(uid))
            .expect("offered");
        a.apply(&Action::PaletteRun {
            query: name,
            at: Some(at),
        })
        .unwrap();
        assert_eq!(a.selected, Some(uid));
        assert_eq!(a.mods.filter(), "");
        let (side, row) = a.palette.reveal.unwrap();
        assert_eq!(side, Side::Inactive);
        assert_eq!(
            a.mods.rows(Side::Inactive)[row],
            crate::model::Row::Mod(uid)
        );
    }
}
