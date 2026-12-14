//! The command palette: every action that makes sense right now, plus "go to mod", found by
//! typing. Entries are built from `Action`s each time, so the palette stays in step with what
//! the toolbar and panels can do and never offers something that would only refuse.

use rimstack_core::base::sentence::Sentence;
use rimstack_core::{say, say_n};
use rune::TextEdit;
use rune_kit::headless::score_combobox_match;

use crate::app::{Action, App};
use crate::language::{Language, tr};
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
    wording: Option<Sentence>,
    /// Keycaps, with "Mod" for Ctrl (⌘ on macOS).
    pub keys: &'static [&'static str],
    pub run: Run,
}

impl Entry {
    pub fn shown(&self, language: &Language) -> String {
        match &self.wording {
            Some(wording) => wording.put(language),
            None => self.label.clone(),
        }
    }
}

fn entry(
    group: &'static str,
    wording: Sentence,
    keys: &'static [&'static str],
    a: Action,
) -> Entry {
    Entry {
        group,
        label: wording.to_string(),
        wording: Some(wording),
        keys,
        run: Run::Act(a),
    }
}

pub(crate) fn selected_command(wording: Sentence, action: Action) -> Entry {
    entry("Selected mod", wording, &[], action)
}

/// Ctrl+1..9 by tab position; enough for every tab there is or will be.
const SCREEN_KEYS: [&[&str]; 10] = [
    &["Mod", "1"],
    &["Mod", "2"],
    &["Mod", "3"],
    &["Mod", "4"],
    &["Mod", "5"],
    &["Mod", "6"],
    &["Mod", "7"],
    &["Mod", "8"],
    &["Mod", "9"],
    &["Mod", "0"],
];

/// The commands that make sense now, in the order an empty palette lists them.
pub fn commands(s: &App) -> Vec<Entry> {
    let mut out = Vec::new();
    let order = "Load order";
    out.push(entry("Game", say!("Play RimWorld"), &[], Action::Play));
    out.push(entry("Game", say!("Mod answers"), &[], Action::AnswersOpen));
    let changes = s.mods.changes();
    if s.sort.is_some() {
        out.push(entry(order, say!("Keep the sort"), &[], Action::SortApply));
        out.push(entry(
            order,
            say!("Cancel the sort"),
            &[],
            Action::SortCancel,
        ));
    } else {
        out.push(entry(order, say!("Sort the load order"), &[], Action::Sort));
        out.push(entry(order, say!("Preview sort"), &[], Action::SortPreview));
    }
    if changes > 0 && s.game.is_some() && !s.is_saving() {
        out.push(entry(
            order,
            say!("Save the load order"),
            &["Mod", "S"],
            Action::Save,
        ));
    }
    if changes > 0 {
        out.push(entry(
            order,
            say!("Revert to the saved load order"),
            &[],
            Action::Revert,
        ));
    }
    if s.mods.can_undo() {
        out.push(entry(order, say!("Undo"), &["Mod", "Z"], Action::Undo));
    }
    if s.mods.can_redo() {
        out.push(entry(
            order,
            say!("Redo"),
            &["Mod", "Shift", "Z"],
            Action::Redo,
        ));
    }
    if !s.mods.filter().is_empty() {
        let text = String::new();
        out.push(entry(
            order,
            say!("Clear filter"),
            &[],
            Action::Filter { text },
        ));
    }
    let (errors, advisories) = s.issues();
    if !errors.is_empty() || !advisories.is_empty() {
        let view = crate::workbench::Inspector::Issues;
        out.push(entry(
            order,
            say!("Show issues"),
            &[],
            Action::Inspect { view },
        ));
        out.push(entry(
            order,
            say!("Next issue"),
            &[],
            Action::IssueStep { by: 1 },
        ));
    }
    if s.logs.loaded.is_some() {
        out.push(entry(
            "Game",
            say!("Read the log again"),
            &[],
            Action::LogsReread,
        ));
    }
    let filter = "Filter";
    let waiting = s.mod_updates.remote.count() > 0;
    for (offered, wording, word) in [
        (
            !errors.is_empty(),
            say!("Mods with errors"),
            crate::filter::ERRORS,
        ),
        (
            !advisories.is_empty(),
            say!("Mods with warnings"),
            crate::filter::WARNINGS,
        ),
        (
            !s.textures.pairs().is_empty(),
            say!("Mods sharing textures"),
            crate::filter::CONFLICT,
        ),
        (waiting, say!("Mods with an update"), crate::filter::UPDATED),
        (true, say!("Mods with code"), "has:code"),
        (true, say!("Local mods"), "is:local"),
    ] {
        if offered {
            let text = word.to_owned();
            out.push(entry(filter, wording, &[], Action::ShowFiltered { text }));
        }
    }
    if s.game.is_some() {
        if !s.live.is_rereading() {
            let label = say!("Read the mod folders again");
            out.push(entry("Game", label, &[], Action::ModsReread));
        }
        if !s.saves.is_reading() {
            let label = say!("Read the saves again");
            out.push(entry("Game", label, &[], Action::SavesRead));
        }
        if s.saves.backing.is_none() {
            let label = say!("Back up the newest save");
            out.push(entry("Game", label, &[], Action::SaveBackUp));
        }
    }
    match &s.hunt {
        None if !s.mods.list(Side::Active).is_empty() => {
            out.push(entry(
                order,
                say!("Find the broken mod"),
                &[],
                Action::HuntStart,
            ));
        }
        None => {}
        Some(h) => {
            if s.view() != crate::workbench::View::Hunt {
                let view = crate::workbench::Inspector::Hunt;
                out.push(entry(
                    order,
                    say!("Show the mod hunt"),
                    &[],
                    Action::Inspect { view },
                ));
            }
            if h.asking() {
                let (broken, works) = (
                    Action::HuntAnswer { works: false },
                    Action::HuntAnswer { works: true },
                );
                out.push(entry(order, say!("Mod hunt: still broken"), &[], broken));
                out.push(entry(order, say!("Mod hunt: works now"), &[], works));
            }
            if h.found().is_some() {
                let label = say!("Mod hunt: my list without the mod found");
                out.push(entry(order, label, &[], Action::HuntDropFound));
            }
            let label = say!("Stop the mod hunt and put the list back");
            out.push(entry(order, label, &[], Action::HuntCancel));
        }
    }
    let all_needed = s.deps().all_needed_inactive(&s.mods);
    if !all_needed.is_empty() {
        let n = all_needed.len();
        out.push(entry(
            order,
            say_n!(
                n,
                "Activate all {} needed mod",
                "Activate all {} needed mods"
            ),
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
            say!("Launch RimWorld anyway"),
            &[],
            Action::PlayForce,
        ));
    }
    if !advisories.is_empty() {
        let label = say!(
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
            true => say!("Remove {} from the load order", name),
            false => say!("Add {} to the load order", name),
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
                say!(
                    "Activate {} with {}",
                    name,
                    say_n!(pull_in, "{} requirement", "{} requirements").inside()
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
                say!(
                    "Deactivate {} and {}",
                    name,
                    say_n!(breaking_deps, "{} dependent", "{} dependents").inside()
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
                say!("Fix issues for {}", name),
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
                say!("Show {} in Load order tab", name),
                &["Alt", "L"],
                Action::DetailsTab {
                    tab: crate::workbench::DetailsTab::Order,
                },
            ));
        }
        if active {
            // By `#uid`, which two mods with one name can't mix up.
            for (by, wording) in [
                (-1, say!("Load {} earlier", name)),
                (1, say!("Load {} later", name)),
            ] {
                let name = format!("#{uid}");
                out.push(entry(
                    "Selected mod",
                    wording,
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
            say!("Skip this mod"),
            &["←"],
            Action::SwipeSkip,
        ));
        out.push(entry(
            "Mod Swipe",
            say!("Add this mod"),
            &["→"],
            Action::SwipeAdd,
        ));
    }
    if !s.skipped.is_empty() {
        out.push(entry(
            "Mod Swipe",
            say!("Start Mod Swipe over"),
            &[],
            Action::SwipeRestart,
        ));
    }
    for (n, screen) in crate::layout::Screen::TABS.into_iter().enumerate() {
        if screen != s.screen {
            out.push(entry(
                "Go to",
                Sentence::named(screen.title()),
                SCREEN_KEYS.get(n).copied().unwrap_or(&[]),
                Action::Screen { screen },
            ));
        }
    }
    if s.screen != crate::layout::Screen::Settings {
        out.push(entry("Go to", say!("Settings"), &[], Action::SettingsOpen));
    }
    let settings = "Settings";
    for theme in s.settings.choices() {
        if theme.name != s.settings.prefs.theme {
            let label = say!("Theme: {}", tr(&theme.label));
            let action = Action::ThemeSet { theme: theme.name };
            out.push(entry(settings, label, &[], action));
        }
    }
    for density in crate::prefs::ModRows::ALL {
        if density != s.settings.prefs.mod_rows {
            let label = say!("{} mod rows", Sentence::named(density.label()).inside());
            out.push(entry(settings, label, &[], Action::ModRows { density }));
        }
    }
    let on = !s.settings.prefs.reduce_motion;
    let label = match on {
        true => say!("Reduce motion"),
        false => say!("Allow motion"),
    };
    out.push(entry(settings, label, &[], Action::ReduceMotion { on }));
    let on = !s.settings.prefs.rail_compact;
    let label = match on {
        true => say!("Fold the sidebar to icons"),
        false => say!("Show the sidebar's labels"),
    };
    out.push(entry(settings, label, &[], Action::SidebarCompact { on }));
    out.push(entry(
        "Go to",
        say!("Modpack editor"),
        &[],
        Action::ModpackExportAsk,
    ));
    out.push(entry(
        settings,
        say!("Download the community rules"),
        &[],
        Action::CommunityFetch,
    ));
    out.push(entry("Go to", say!("Messages"), &[], Action::NoticesOpen));
    let report = say!("Report a problem");
    out.push(entry("Go to", report, &[], Action::ReportProblem));
    out.push(entry(
        "Go to",
        say!("Keyboard shortcuts"),
        &["F1"],
        Action::ShortcutsOpen,
    ));
    // The first run's steps again, to choose the game's folders or look again.
    out.push(entry(
        "Go to",
        say!("Setup: game folders and first-run choices"),
        &[],
        Action::FirstRunShow { step: Some(0) },
    ));
    out.push(entry(
        "Go to",
        say!("Take the tour"),
        &[],
        Action::TourStart,
    ));
    out.push(entry(
        "Go to",
        if s.chat.float_open {
            say!("Minimise the assistant")
        } else {
            say!("Open the assistant chat")
        },
        &["Mod", "J"],
        Action::AssistantFloat {
            open: !s.chat.float_open,
        },
    ));
    if !s.layout.contains(&Panel::Assistant) {
        out.push(entry(
            "Go to",
            say!("Ask the assistant"),
            &[],
            Action::Open {
                panel: Panel::Assistant,
            },
        ));
    }
    let layout = "Layout";
    if s.is_customizing() {
        out.push(entry(
            layout,
            say!("Done customizing"),
            &[],
            Action::CustomizeDone,
        ));
        out.push(entry(
            layout,
            say!("Cancel customizing"),
            &["Esc"],
            Action::CustomizeCancel,
        ));
    } else {
        out.push(entry(
            layout,
            say!("Customize the layout"),
            &[],
            Action::Customize,
        ));
    }
    out.push(entry(
        layout,
        say!("Copy setup code (share this layout)"),
        &[],
        Action::SetupExport {
            name: None,
            include_theme: true,
        },
    ));
    if s.setup_before.is_some() {
        out.push(entry(
            layout,
            say!("Undo imported setup"),
            &[],
            Action::SetupUndo,
        ));
    }
    for preset in Preset::ALL {
        let label = say!("{} layout", Sentence::named(preset.label()).inside());
        out.push(entry(layout, label, &[], Action::Preset { preset }));
    }
    for nav in crate::prefs::Nav::ALL {
        if nav != s.settings.prefs.nav {
            let label = say!("Navigation: {}", Sentence::named(nav.label()).inside());
            out.push(entry(layout, label, &[], Action::Navigation { nav }));
        }
    }
    // Rearranging single panels is what customizing is for, so only then are they offered.
    if s.is_customizing() {
        if Panel::ALL.iter().any(|p| s.layout.is_maximized(p)) {
            out.push(entry(
                layout,
                say!("Restore the layout"),
                &[],
                Action::Restore,
            ));
        }
        for panel in Panel::ALL
            .into_iter()
            .filter(|p| !matches!(p, Panel::Sort | Panel::Survey | Panel::Settings))
        {
            let title = Sentence::named(panel.title());
            if !s.layout.contains(&panel) {
                out.push(entry(
                    "Panels",
                    say!("Dock {} here", title.inside()),
                    &[],
                    Action::Open { panel },
                ));
                continue;
            }
            out.push(entry(
                "Panels",
                say!("Close {}", title.inside()),
                &[],
                Action::Close { panel },
            ));
            if !s.layout.is_maximized(&panel) {
                let label = say!("Fill the window with {}", title.inside());
                out.push(entry("Panels", label, &[], Action::Maximize { panel }));
            }
        }
    }
    for (expansions, label) in [
        (false, say!("New list: only the game")),
        (true, say!("New list: the game and its expansions")),
    ] {
        out.push(entry("Lists", label, &[], Action::ListNew { expansions }));
    }
    if s.rentry.web.is_some() {
        let label = say!("Share on Rentry.co");
        out.push(entry("Lists", label, &[], Action::RentryAsk));
    }
    let name = None;
    out.push(entry(
        "Lists",
        say!("Copy the load order as text"),
        &[],
        Action::ListExport { name },
    ));
    for k in &s.lists.kept {
        let name = k.name.clone();
        out.push(entry(
            "Lists",
            say!("Load list: {}", name),
            &[],
            Action::ListLoad { name: name.clone() },
        ));
        let copy = Action::ListExport {
            name: Some(name.clone()),
        };
        out.push(entry(
            "Lists",
            say!("Copy list as text: {}", name),
            &[],
            copy,
        ));
        if k.from == crate::lists::Origin::RimHub {
            out.push(entry(
                "Lists",
                say!("Delete list: {}", name),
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
            let label = e.shown(language);
            let group = language.word(e.group);
            let best = score(&e.label)
                .max(score(&format!("{} {}", e.group, e.label)).map(|s| s - 4))
                .max(score(&label))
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
                    wording: None,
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
        say!("Save the load order as list “{}”", name),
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
    fn filter_shortcuts_go_to_the_mods_and_themes_are_offered() {
        let mut a = App::demo();
        a.apply(&Action::SettingsOpen).unwrap();
        a.apply(&Action::PaletteRun {
            query: "local mods".into(),
            at: None,
        })
        .unwrap();
        assert_eq!(a.screen, crate::layout::Screen::Mods);
        assert_eq!(a.mods.filter(), "is:local");
        // `is:error` shows exactly the mods the Issues view names as errors.
        a.apply(&Action::ShowFiltered {
            text: "is:error".into(),
        })
        .unwrap();
        let broken: std::collections::HashSet<u32> = a.issues().0.iter().map(|p| p.uid).collect();
        assert_eq!(
            a.mods.matched(Side::Active) + a.mods.matched(Side::Inactive),
            broken.len()
        );
        let offered = |a: &App, label: &str| commands(a).iter().any(|e| e.label == label);
        assert!(offered(&a, "Theme: Daylight"));
        assert!(offered(&a, "Reduce motion"));
        // The made-up mods have no folders or saves to act on.
        assert!(!offered(&a, "Back up the newest save"));
        assert!(a.apply(&Action::ModsReread).is_err());
        assert!(a.apply(&Action::SaveBackUp).is_err());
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
    fn a_formatted_command_matches_english_and_translated_labels() {
        let mut app = App::demo();
        app.settings.prefs.language = Some("de".into());
        app.apply(&Action::ListSave {
            name: "Mine".into(),
        })
        .unwrap();
        let want = Run::Act(Action::ListLoad {
            name: "Mine".into(),
        });
        for query in ["Load list: Mine", "Liste laden: Mine"] {
            let found = matches(&app, query);
            assert!(found.iter().any(|entry| entry.run == want), "{query}");
        }
        let command = commands(&app)
            .into_iter()
            .find(|entry| entry.run == want)
            .unwrap();
        assert_eq!(
            command.shown(crate::language::find("de").unwrap()),
            "Liste laden: Mine"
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
