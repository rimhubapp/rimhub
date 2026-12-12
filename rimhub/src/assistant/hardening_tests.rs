//! Tests for the review's fixes: undo at a full stack, globs, file jobs, the screen tool, the
//! cards' wording and the limits on titles.

use std::fs;

use serde_json::json;

use super::files;
use super::proposals::Status;
use super::proposals_tests::{app, order, propose_both};
use super::tools::*;
use crate::app::{Action, App};
use crate::model::Side;

#[test]
fn one_undo_step_even_when_the_undo_stack_is_full_and_a_failure_puts_everything_back() {
    let (mut a, _) = app("full");
    // Fill the stack (100 deep) with edits of the player's own.
    for i in 0..110 {
        let (name, before) = match i % 2 {
            0 => ("Made-up 1", "Made-up 0"),
            _ => ("Made-up 0", "Made-up 1"),
        };
        a.apply(&Action::MoveBefore {
            name: name.into(),
            before: before.into(),
        })
        .unwrap();
    }
    let full = a.mods.undo_len();
    assert_eq!(full, 100);
    let start = order(&a);
    let (moves, _) = propose_both(&mut a);
    a.apply(&Action::AssistantApprove { id: moves }).unwrap();
    assert_ne!(order(&a), start);
    assert_eq!(a.mods.undo_len(), full, "one step in, the oldest out");
    a.apply(&Action::Undo).unwrap();
    assert_eq!(order(&a), start, "one Undo takes both moves back");
    assert_eq!(a.mods.undo_len(), full - 1);

    // A failing action in the middle: nothing is kept, and undo and redo are as they were.
    let (undo, redo) = (a.mods.undo_len(), a.mods.can_redo());
    let (moves, _) = propose_both(&mut a);
    for p in &mut a.assistant.proposals {
        if p.id == moves {
            p.actions[1] = Action::MoveBefore {
                name: "#9999".into(),
                before: "#0".into(),
            };
        }
    }
    let start = order(&a);
    assert!(a.apply(&Action::AssistantApprove { id: moves }).is_err());
    assert_eq!(order(&a), start, "the first move was put back");
    assert_eq!((a.mods.undo_len(), a.mods.can_redo()), (undo, redo));
    assert_eq!(a.assistant.get(moves).unwrap().status, Status::Pending);
}

#[test]
fn moves_need_active_mods_and_cards_say_what_else_changes() {
    let (mut a, _) = app("cards");
    let refused = call_now(
        &mut a,
        "propose_order",
        &json!({ "moves": [{ "name": "Spare 0", "before": "Made-up 1" }] }),
    );
    assert!(refused.unwrap_err().contains("propose_activation"));
    assert!(a.assistant.proposals.is_empty());

    // With the demo's seeded requirements, turning on the top of a chain turns on the rest.
    let mut d = App::demo();
    let roles = crate::deps::DemoRoles::for_mods(&d.mods).unwrap();
    let top = format!("#{}", roles.inact_chain_top);
    let said = call_now(&mut d, "propose_activation", &json!({ "on": [top] })).unwrap();
    let line = said["lines"][0].as_str().unwrap();
    assert!(line.contains("(also turns on: "), "{line}");

    // A model's title is cut, cleaned and kept apart from the card's own heading.
    let said = call_now(
        &mut a,
        "propose_sort",
        &json!({ "title": format!("Trust me\n{}", "x".repeat(500)) }),
    )
    .unwrap();
    let p = a.assistant.get(said["proposal"].as_u64().unwrap()).unwrap();
    assert_eq!(p.title, "Sort");
    let said_title = p.said_title.clone().unwrap();
    assert_eq!(said_title.chars().count(), super::proposals::TITLE_CHARS);
    assert!(!said_title.contains('\n'));

    let hunt = call_now(&mut a, "propose_hunt", &json!({})).unwrap();
    let line = hunt["lines"][0].as_str().unwrap();
    for part in [
        "bisect.json",
        "save-before-search",
        "deletes older",
        "Before the mod hunt",
    ] {
        assert!(line.contains(part), "{part}");
    }
}

#[test]
fn a_glob_is_cheap_however_it_is_written() {
    use files::{check_glob, glob_match};
    assert!(glob_match("**/*.xml", "a.xml") && glob_match("**/*.xml", "Defs/x/a.XML"));
    assert!(glob_match("*.xml", "a.xml") && !glob_match("*.xml", "x/a.xml"));
    assert!(glob_match("Defs/**", "Defs/a/b.xml") && glob_match("a?c", "abc"));
    assert!(!glob_match("a?c", "a/c"));
    // The first matcher took exponential time on patterns like these.
    let start = std::time::Instant::now();
    assert!(!glob_match("*a*a*a*a*a*a*a*b", &"a".repeat(2_000)));
    assert!(!glob_match("**a**a**a**a**a**a**b", &"a/".repeat(1_000)));
    assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
    assert!(check_glob(&"*a".repeat(9)).is_err(), "too many stars");
    assert!(check_glob(&"a".repeat(201)).is_err(), "too long");
    assert!(check_glob("**/*.xml").is_ok());
}

#[test]
fn a_page_always_moves_on_even_when_len_is_shorter_than_a_character() {
    let root = std::env::temp_dir().join(format!("rimhub-ai-tiny-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), "é€x").unwrap();
    let (mut at, mut got) = (0, String::new());
    for _ in 0..10 {
        let page = files::read_page(&root, "a.txt", at, 1).unwrap();
        assert!(!page.text.is_empty(), "at {at}");
        got.push_str(&page.text);
        match page.next_from {
            Some(n) => at = n,
            None => break,
        }
    }
    assert_eq!(got, "é€x");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn file_work_comes_back_as_a_job_and_the_screen_tool_is_limited() {
    let mut app = App::demo();
    let name = app
        .mods
        .get(app.mods.list(Side::Active)[0])
        .unwrap()
        .name
        .clone();
    let args = json!({ "id": name, "path": "About/About.xml" });
    assert!(matches!(
        call(&mut app, "read_mod_file", &args),
        Ok(Outcome::Job(_))
    ));
    assert!(matches!(
        call(&mut app, "mod_files", &json!({ "id": name })),
        Ok(Outcome::Job(_))
    ));
    assert!(matches!(
        call(&mut app, "state", &json!({})),
        Ok(Outcome::Done(_))
    ));
    let read = call_now(&mut app, "read_mod_file", &args).unwrap();
    assert!(read["text"].as_str().unwrap().contains("ModMetaData"));
    // An empty or silly def name or glob is refused before any file is opened.
    assert!(call(&mut app, "find_def", &json!({ "def_name": "  " })).is_err());
    assert!(
        call(
            &mut app,
            "mod_files",
            &json!({ "id": name, "glob": "*".repeat(30) })
        )
        .is_err()
    );
    // A find_def with no budget reads nothing.
    let mut none = 0;
    assert!(
        files::Files::MadeUp(3, "X".into())
            .find_def("Any", &mut none)
            .is_empty()
    );

    for ok in ["mods", "logs", "lists"] {
        assert!(
            call_now(&mut app, "screen", &json!({ "screen": ok })).is_ok(),
            "{ok}"
        );
    }
    for refused in [
        "downloads",
        "workshop",
        "timelapse",
        "textures",
        "saves",
        "settings",
    ] {
        assert!(
            call_now(&mut app, "screen", &json!({ "screen": refused })).is_err(),
            "{refused}"
        );
    }
}
