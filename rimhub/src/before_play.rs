//! What stands between the player and the game: the "Before you play" popup Play opens when
//! something is in the way (RimStack's `ui/play.rs`), the Play-and-launch settings, and what the
//! window does when the game is running or has emptied its list.
//!
//! **The popup.** Play with nothing in the way starts the game. Otherwise it opens a list of what
//! is in the way (mods whose problems will cause errors, a sort that would move mods, unsaved
//! changes), each a row with its one quiet fix (Show or Find the broken mod, Sort, Save and
//! play), and a footer to play: as it is, or after saving. Nothing is saved, sorted or started without the player
//! choosing it. Playing from the popup starts the game with the list *saved in the file*, which is
//! what the game reads.
//!
//! **Sort.** RimStack knows whether Sort would move anything all the time, from a background
//! scan. RimHub checks mod files only when asked to sort, so the popup knows it only when a sort
//! is on show; "Sort first" is offered then, and when problems may be an order's.

use rune::TextEdit;

use crate::app::{Action, App};
use crate::language::tr;
use crate::layout::Screen;
use crate::tr_n;
use crate::workbench::Inspector;

/// The popup, and what Play does once a save it asked for lands.
pub struct State {
    pub open: bool,
    /// Save and play: the save is under way, and the game starts when it has landed.
    after_save: bool,
    /// Settings' launch arguments box (view state; each edit is an `Action::LaunchArguments`).
    pub arguments: TextEdit,
}

impl Default for State {
    fn default() -> Self {
        State {
            open: false,
            after_save: false,
            arguments: TextEdit::new(""),
        }
    }
}

impl State {
    /// The box shows what the settings kept: call it once they're read.
    pub fn show_kept(&mut self, arguments: &str) {
        self.arguments = TextEdit::new(arguments);
    }

    pub fn saving_then_play(&self) -> bool {
        self.after_save
    }
}

/// What is in the way of playing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InTheWay {
    /// Mods whose problems will cause errors in the game.
    pub errors: usize,
    /// How many mods a sort on show would move.
    pub sort: Option<usize>,
    /// The load order has changes the saved file doesn't.
    pub unsaved: bool,
}

impl InTheWay {
    pub fn count(&self) -> usize {
        usize::from(self.errors > 0) + usize::from(self.sort.is_some()) + usize::from(self.unsaved)
    }

    /// One short row for each thing in the way, in the order the popup shows them.
    pub fn rows(&self) -> Vec<(Way, String)> {
        let mut said = Vec::new();
        if self.errors > 0 {
            said.push((
                Way::Errors,
                tr_n!(self.errors, "{} mod has errors", "{} mods have errors"),
            ));
        }
        if let Some(n) = self.sort {
            said.push((
                Way::Sort,
                tr_n!(n, "Sorting would move {} mod", "Sorting would move {} mods"),
            ));
        } else if self.errors > 0 {
            // No sort is on show, yet an order may be behind the errors: Sort shows what it
            // would change before anything does.
            said.push((Way::Sort, tr("Sorting may fix some of them").into()));
        }
        if self.unsaved {
            said.push((
                Way::Unsaved,
                tr("Unsaved changes: the game starts with the saved list").into(),
            ));
        }
        said
    }
}

/// What a row of the popup is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Errors,
    Sort,
    Unsaved,
}

impl App {
    pub fn in_the_way(&self) -> InTheWay {
        let mut uids: Vec<u32> = self.issues().0.iter().map(|p| p.uid).collect();
        uids.sort_unstable();
        uids.dedup();
        InTheWay {
            errors: uids.len(),
            sort: self.sort.as_ref().map(|preview| preview.moves.len()),
            unsaved: self.game.is_some() && self.mods.changes() != 0,
        }
    }
}

/// Play: starts the game, or opens the popup when something is in the way.
pub fn press(s: &mut App) -> Result<String, String> {
    if s.game.is_none() {
        return Err(tr(
            "These are made-up mods, so there's no RimWorld to start: run RimHub with --installed to play",
        )
        .into());
    }
    if s.live.running {
        return Err(
            tr("RimWorld is running. It reads the list of mods only when it starts.").into(),
        );
    }
    if s.in_the_way().count() == 0 {
        s.play.open = false;
        return crate::play::launch(s);
    }
    s.play.open = !s.play.open;
    Ok(if s.play.open {
        tr("Before you play").into()
    } else {
        String::new()
    })
}

/// Starts the game with the list the file holds, whatever is in the way.
pub fn force(s: &mut App) -> Result<String, String> {
    s.play.open = false;
    s.dep_prompt = None;
    crate::play::launch(s)
}

/// A save Save and play asked for has landed (or failed): start the game with what it wrote.
pub fn saved(s: &mut App, written: bool) {
    if !std::mem::take(&mut s.play.after_save) || !written {
        return;
    }
    s.notice = match crate::play::launch(s) {
        Ok(said) | Err(said) => said,
    };
}

pub fn run(s: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::PlayClose => {
            s.play.open = false;
            Ok(String::new())
        }
        Action::PlaySave => {
            s.play.open = false;
            let said = s.run(&Action::Save)?;
            if s.is_saving() {
                s.play.after_save = true;
                return Ok(said);
            }
            // Written in place (a run without a window), or nothing to write.
            crate::play::launch(s)
        }
        Action::PlaySort => {
            s.play.open = false;
            s.run(&Action::Sort)
        }
        Action::PlayProblems => {
            s.play.open = false;
            let (errors, _) = s.issues();
            let Some(first) = errors.first().map(|p| p.uid) else {
                return Err(tr("No problems to show").into());
            };
            let count = errors.len();
            s.show(Screen::Mods);
            s.inspector = Inspector::Issues;
            s.selected = Some(first);
            s.palette.reveal = s.mods.reveal(first);
            s.dep_prompt = Some(crate::deps::DepPrompt::PlayBlocked { count, first });
            Ok(tr_n!(
                count,
                "{} blocking issue before launch — review Issues or Launch anyway",
                "{} blocking issues before launch — review Issues or Launch anyway"
            ))
        }
        Action::LaunchDirectly { on } => {
            s.settings.prefs.launch_directly = Some(*on);
            s.settings.changed();
            Ok(crate::tr!(
                "{}: {}",
                tr("Play starts the game"),
                tr(if *on { "Directly" } else { "Through Steam" })
            ))
        }
        Action::LaunchArguments { text } => {
            if s.play.arguments.text != *text {
                s.play.arguments = TextEdit::new(text.as_str());
            }
            s.settings.prefs.launch_arguments = text.clone();
            s.settings.changed();
            let shown = text.trim();
            Ok(crate::tr!(
                "{}: {}",
                tr("Launch arguments"),
                if shown.is_empty() { tr("None") } else { shown }
            ))
        }
        Action::GameResetUseLast => {
            let ids = s
                .live
                .reset
                .take()
                .ok_or(tr("The game hasn't emptied its list"))?;
            // The file's list is what the game wrote; the last launch's list becomes an edit
            // of it, which Save writes back.
            if let Some(file) = s.live.outside.take()
                && let Some(game) = s.game.as_mut()
            {
                game.saved_ids = file;
            }
            let n = ids.len();
            let moved = crate::lists::use_ids(s, &ids);
            Ok(if moved {
                tr_n!(n, "Using a list of {} mod", "Using a list of {} mods")
            } else {
                tr("That list is already the load order").into()
            })
        }
        Action::GameResetUseFile => {
            if s.live.reset.take().is_none() {
                return Err(tr("The game hasn't emptied its list").into());
            }
            // The file's list is already the saved one unless the game wrote it while RimHub
            // was open.
            if s.live.outside.is_some() {
                return crate::live::resolve(s, true);
            }
            Ok(tr("Using the file's list").into())
        }
        _ => unreachable!("before_play::run is given only its own actions"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Game;
    use crate::model::{Mods, Side};
    use rimstack_core::mods::demo;
    use rimstack_core::mods::library::Library;
    use rimstack_core::rimworld::modsconfig;

    /// Made-up mods with package IDs, and a `ModsConfig.xml` in a throwaway folder holding them.
    fn fixture() -> (tempfile::TempDir, App) {
        let temp = tempfile::tempdir().unwrap();
        let mut active = demo::generate(3);
        for (i, m) in active.iter_mut().enumerate() {
            m.id = format!("test.mod{i}");
        }
        let inactive: Vec<_> = demo::generate(2)
            .into_iter()
            .enumerate()
            .map(|(i, mut m)| {
                m.id = format!("test.spare{i}");
                m.name = format!("Spare {i}");
                m
            })
            .collect();
        let config = temp.path().join("ModsConfig.xml");
        let ids: Vec<String> = active.iter().map(|m| m.id.clone()).collect();
        std::fs::write(&config, modsconfig_xml(&ids)).unwrap();
        let mut library = Library::default();
        library.active = active.clone();
        let mut app = App::with(Mods::new(active, inactive), "test");
        app.game = Some(Game::at(config, library));
        (temp, app)
    }

    fn modsconfig_xml(ids: &[String]) -> String {
        let lis: String = ids.iter().map(|id| format!("<li>{id}</li>")).collect();
        format!("<ModsConfigData><activeMods>{lis}</activeMods></ModsConfigData>")
    }

    fn spare(app: &App) -> u32 {
        app.mods.list(Side::Inactive)[0]
    }

    #[test]
    fn play_with_nothing_in_the_way_starts_the_game() {
        let (_temp, mut app) = fixture();
        assert_eq!(app.in_the_way().count(), 0);
        // The launch stops at the window check: there is none in a test, and nothing opened.
        let why = app.apply(&Action::Play).unwrap_err();
        assert!(why.contains("live window"), "{why}");
        assert!(!app.play.open);
    }

    #[test]
    fn play_with_unsaved_changes_asks_first_and_playing_anyway_leaves_the_file_alone() {
        let (_temp, mut app) = fixture();
        let uid = spare(&app);
        assert!(app.mods.move_to(uid, Side::Active, None));
        let way = app.in_the_way();
        assert!(way.unsaved);
        assert_eq!(way.count(), 1);
        assert_eq!(
            way.rows(),
            [(
                Way::Unsaved,
                "Unsaved changes: the game starts with the saved list".to_owned()
            )]
        );
        app.apply(&Action::Play).unwrap();
        assert!(app.play.open);
        assert_eq!(app.notice, "Before you play");
        // Play again puts it away, and the close action does too.
        app.apply(&Action::Play).unwrap();
        assert!(!app.play.open);
        app.apply(&Action::Play).unwrap();
        app.apply(&Action::PlayClose).unwrap();
        assert!(!app.play.open);

        app.apply(&Action::Play).unwrap();
        let config = app.game.as_ref().unwrap().config.clone();
        let before = std::fs::read_to_string(&config).unwrap();
        let why = app.apply(&Action::PlayForce).unwrap_err();
        assert!(why.contains("live window"), "{why}");
        assert!(!app.play.open, "playing anyway puts the popup away");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), before);
        assert_eq!(app.mods.changes(), 1, "the edit is still there");
    }

    #[test]
    fn save_and_play_writes_the_list_and_then_starts_the_game() {
        let (_temp, mut app) = fixture();
        let uid = spare(&app);
        assert!(app.mods.move_to(uid, Side::Active, None));
        app.apply(&Action::Play).unwrap();
        // Without a window the save is written in place, and the start then refuses as any
        // headless start does: the order of the two is what's checked.
        let why = app.apply(&Action::PlaySave).unwrap_err();
        assert!(why.contains("live window"), "{why}");
        assert!(!app.play.open);
        assert_eq!(app.mods.changes(), 0, "saved");
        let config = app.game.as_ref().unwrap().config.clone();
        assert_eq!(modsconfig::read(&config).unwrap().active.len(), 4);
    }

    #[test]
    fn save_and_play_waits_for_a_save_that_is_under_way() {
        let (_temp, mut app) = fixture();
        let uid = spare(&app);
        assert!(app.mods.move_to(uid, Side::Active, None));
        app.play.after_save = true;
        // A failed save starts nothing, and forgets the wish.
        app.notice = "Not saved: no".into();
        saved(&mut app, false);
        assert!(!app.play.after_save);
        assert_eq!(app.notice, "Not saved: no");
        // One that landed starts the game (here, as far as a test gets).
        app.play.after_save = true;
        saved(&mut app, true);
        assert!(!app.play.after_save);
        assert!(app.notice.contains("live window"), "{}", app.notice);
    }

    #[test]
    fn a_sort_on_show_is_in_the_way_and_sort_first_shows_it() {
        let (_temp, mut app) = fixture();
        let last = *app.mods.list(Side::Active).last().unwrap();
        let first = app.mods.list(Side::Active)[0];
        app.apply(&Action::MoveBefore {
            name: format!("#{last}"),
            before: format!("#{first}"),
        })
        .unwrap();
        app.apply(&Action::SortPreview).unwrap();
        let moves = app.sort.as_ref().map(|p| p.moves.len());
        assert_eq!(app.in_the_way().sort, moves);
        app.apply(&Action::Play).unwrap();
        assert!(app.play.open);
        app.apply(&Action::PlaySort).unwrap();
        assert!(!app.play.open);
        assert_eq!(app.screen, Screen::Mods);
    }

    #[test]
    fn a_running_game_is_not_played_again() {
        let (_temp, mut app) = fixture();
        app.live.running = true;
        let why = app.apply(&Action::Play).unwrap_err();
        assert!(why.contains("RimWorld is running"), "{why}");
        assert!(!app.play.open);
    }

    #[test]
    fn made_up_mods_have_no_popup() {
        let mut app = App::demo();
        assert!(app.apply(&Action::Play).unwrap_err().contains("made-up"));
        assert!(!app.play.open);
        assert!(!app.in_the_way().unsaved);
    }

    #[test]
    fn show_the_problems_needs_a_problem() {
        let (_temp, mut app) = fixture();
        assert!(app.apply(&Action::PlayProblems).is_err());
    }

    #[test]
    fn the_hunt_closes_the_popup() {
        let (_temp, mut app) = fixture();
        app.play.open = true;
        let _ = app.apply(&Action::HuntStart);
        assert!(!app.play.open);
    }

    #[test]
    fn the_launch_settings_are_kept_as_chosen() {
        let (_temp, mut app) = fixture();
        assert_eq!(app.settings.prefs.launch_directly, None);
        app.apply(&Action::LaunchDirectly { on: true }).unwrap();
        assert_eq!(app.settings.prefs.launch_directly, Some(true));
        assert_eq!(app.notice, "Play starts the game: Directly");
        app.apply(&Action::LaunchDirectly { on: false }).unwrap();
        assert_eq!(app.notice, "Play starts the game: Through Steam");
        app.apply(&Action::LaunchArguments {
            text: "-popupwindow".into(),
        })
        .unwrap();
        assert_eq!(app.settings.prefs.launch_arguments, "-popupwindow");
        assert_eq!(app.play.arguments.text, "-popupwindow");
        app.apply(&Action::LaunchArguments { text: "".into() })
            .unwrap();
        assert_eq!(app.notice, "Launch arguments: None");
        // They survive the settings file.
        let json = serde_json::to_string(&crate::prefs::Prefs {
            launch_directly: Some(true),
            launch_arguments: "-logfile".into(),
            ..Default::default()
        })
        .unwrap();
        let (prefs, _) = crate::prefs::parse(&json);
        assert_eq!(prefs.launch_directly, Some(true));
        assert_eq!(prefs.launch_arguments, "-logfile");
    }

    #[test]
    fn using_the_last_launchs_list_after_the_game_emptied_it_is_an_unsaved_edit() {
        let (_temp, mut app) = fixture();
        let config = app.game.as_ref().unwrap().config.clone();
        // The game wrote a list with one mod in it while RimHub was open.
        std::fs::write(&config, modsconfig_xml(&["test.mod0".into()])).unwrap();
        app.live.outside = Some(vec!["test.mod0".into()]);
        app.live.reset = Some(vec![
            "test.mod0".into(),
            "test.spare0".into(),
            "test.gone".into(),
        ]);
        app.apply(&Action::GameResetUseLast).unwrap();
        assert_eq!(app.notice, "Using a list of 3 mods");
        assert!(app.live.reset.is_none() && app.live.outside.is_none());
        // Mods that are no longer installed are left out.
        assert_eq!(app.mods.active_ids(), ["test.mod0", "test.spare0"]);
        assert_eq!(app.game.as_ref().unwrap().saved_ids, ["test.mod0"]);
        assert!(app.mods.changes() > 0, "unsaved until Save writes it");
        assert!(app.apply(&Action::GameResetUseLast).is_err());
        app.apply(&Action::Undo).unwrap();
        assert_eq!(
            app.mods.active_ids(),
            ["test.mod0", "test.mod1", "test.mod2"]
        );
    }

    #[test]
    fn using_the_files_list_after_the_game_emptied_it_takes_the_file_s() {
        let (_temp, mut app) = fixture();
        app.live.outside = Some(vec!["test.mod0".into()]);
        app.live.reset = Some(vec!["test.mod0".into(), "test.mod1".into()]);
        app.apply(&Action::GameResetUseFile).unwrap();
        assert_eq!(app.mods.active_ids(), ["test.mod0"]);
        assert!(app.live.reset.is_none() && app.live.outside.is_none());
        assert!(app.apply(&Action::GameResetUseFile).is_err());

        // Seen at start, with the file already the list: just let it be.
        app.live.reset = Some(vec!["test.mod0".into(), "test.mod1".into()]);
        app.apply(&Action::GameResetUseFile).unwrap();
        assert!(app.live.reset.is_none());
    }
}
