//! A3's tests: approving runs exactly the listed Actions as one undo step, dismissing changes
//! nothing, a stale proposal is refused, and nothing writes `ModsConfig.xml` before Save.

use rimstack_core::mods::demo;
use rimstack_core::mods::library::Library;
use serde_json::json;

use super::proposals::Status;
use super::tools::call_now;
use crate::app::{Action, App};
use crate::game::Game;
use crate::model::{Mods, Side};

/// 8 active mods and 3 spare ones, made up, with a `ModsConfig.xml` in a folder of its own.
pub(super) fn app(tag: &str) -> (App, std::path::PathBuf) {
    let mut active = demo::generate(8);
    for (i, m) in active.iter_mut().enumerate() {
        m.id = format!("test.mod{i}");
        m.name = format!("Made-up {i}");
    }
    let inactive: Vec<_> = demo::generate(3)
        .into_iter()
        .enumerate()
        .map(|(i, mut m)| {
            m.id = format!("test.spare{i}");
            m.name = format!("Spare {i}");
            m
        })
        .collect();
    let dir = std::env::temp_dir().join(format!("rimhub-ai-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("ModsConfig.xml");
    let lis: String = active
        .iter()
        .map(|m| format!("\n    <li>{}</li>", m.id))
        .collect();
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ModsConfigData>\n  <version>1.6</version>\n  <activeMods>{lis}\n  </activeMods>\n</ModsConfigData>\n"
    );
    std::fs::write(&config, xml).unwrap();
    let mut library = Library::default();
    library.active = active.clone();
    let mut app = App::with(Mods::new(active, inactive), "test");
    app.game = Some(Game::at(config.clone(), library));
    (app, config)
}

pub(super) fn order(app: &App) -> Vec<String> {
    app.mods
        .list(Side::Active)
        .iter()
        .map(|&u| app.mods.get(u).unwrap().name.clone())
        .collect()
}

pub(super) fn propose_both(app: &mut App) -> (u64, u64) {
    let moved = call_now(
        app,
        "propose_order",
        &json!({ "moves": [
            { "name": "Made-up 6", "before": "Made-up 1" },
            { "name": "Made-up 0", "after": "test.mod7" } ] }),
    )
    .unwrap();
    let switched = call_now(
        app,
        "propose_activation",
        &json!({ "on": ["Spare 1"], "off": ["Made-up 3"] }),
    )
    .unwrap();
    (
        moved["proposal"].as_u64().unwrap(),
        switched["proposal"].as_u64().unwrap(),
    )
}

#[test]
fn approving_runs_exactly_the_listed_actions_and_undo_reverts_them_as_one_step() {
    let (mut a, _) = app("approve");
    let (mut by_hand, _) = app("approve-hand");
    let start = order(&a);
    let (moves, _) = propose_both(&mut a);
    assert_eq!(order(&a), start, "a proposal changes nothing");
    let listed = a.assistant.get(moves).unwrap().actions.clone();
    assert_eq!(listed.len(), 2);

    let undo_before = a.mods.undo_len();
    a.apply(&Action::AssistantApprove { id: moves }).unwrap();
    for action in &listed {
        by_hand.apply(action).unwrap();
    }
    assert_eq!(
        order(&a),
        order(&by_hand),
        "the same as running them by hand"
    );
    assert_ne!(order(&a), start);
    assert_eq!(
        a.mods.undo_len(),
        undo_before + 1,
        "two moves are one undo step"
    );
    assert_eq!(a.assistant.get(moves).unwrap().status, Status::Approved);
    a.apply(&Action::Undo).unwrap();
    assert_eq!(order(&a), start, "one Undo takes both moves back");

    // Turning mods on and off: also one step, with requirements and dependents as the Actions do.
    let (mut a, _) = app("approve-switch");
    let start = order(&a);
    let (_, switch) = propose_both(&mut a);
    a.apply(&Action::AssistantApprove { id: switch }).unwrap();
    assert!(order(&a).contains(&"Spare 1".to_string()));
    assert!(!order(&a).contains(&"Made-up 3".to_string()));
    a.apply(&Action::Undo).unwrap();
    assert_eq!(order(&a), start);
    assert_eq!(
        a.apply(&Action::AssistantApprove { id: switch }),
        Err("That proposal was already approved".into())
    );
}

#[test]
fn dismissing_changes_nothing() {
    let (mut a, _) = app("dismiss");
    let (moves, _) = propose_both(&mut a);
    let (start, undo) = (order(&a), a.mods.undo_len());
    a.apply(&Action::AssistantDismiss { id: moves }).unwrap();
    assert_eq!(order(&a), start);
    assert_eq!(a.mods.undo_len(), undo);
    assert_eq!(a.assistant.get(moves).unwrap().status, Status::Dismissed);
    assert_eq!(
        a.apply(&Action::AssistantApprove { id: moves }),
        Err("That proposal was already dismissed".into())
    );
    assert_eq!(
        order(&a),
        start,
        "a dismissed proposal can't be approved later"
    );
    assert!(
        a.apply(&Action::AssistantDismiss { id: 999 }).is_err(),
        "an unknown proposal is refused"
    );
}

#[test]
fn a_stale_proposal_is_refused_with_a_reason() {
    let (mut a, _) = app("stale");
    let (moves, switch) = propose_both(&mut a);
    // The player moves a mod the proposal names.
    a.apply(&Action::MoveBefore {
        name: "Made-up 6".into(),
        before: "Made-up 5".into(),
    })
    .unwrap();
    let after_hand_move = order(&a);
    let said = a
        .apply(&Action::AssistantApprove { id: moves })
        .unwrap_err();
    assert!(
        said.contains("Made-up 6") && said.contains("out of date"),
        "{said}"
    );
    // Another proposal made against the old order is stale too, even for a mod nobody touched.
    let said = a
        .apply(&Action::AssistantApprove { id: switch })
        .unwrap_err();
    assert!(said.contains("out of date"), "{said}");
    assert_eq!(order(&a), after_hand_move, "a refusal changes nothing");
    assert_eq!(a.assistant.get(moves).unwrap().status, Status::Pending);

    // A mod taken out of the order since: refused as well.
    let (mut b, _) = app("stale-off");
    let (moves, _) = propose_both(&mut b);
    b.apply(&Action::Deactivate {
        name: "Made-up 1".into(),
    })
    .unwrap();
    assert!(b.apply(&Action::AssistantApprove { id: moves }).is_err());

    // A proposal naming a mod that doesn't exist is refused when it is made.
    let (mut c, _) = app("stale-unknown");
    let refused = call_now(
        &mut c,
        "propose_order",
        &json!({ "moves": [{ "name": "No Such Mod", "before": "Made-up 1" }] }),
    );
    assert!(refused.unwrap_err().contains("No Such Mod"));
    assert!(c.assistant.proposals.is_empty());
    // And the ones that would be a write are not proposals.
    assert!(call_now(&mut c, "propose_save", &json!({})).is_err());
}

#[test]
fn nothing_writes_modsconfig_before_save() {
    let (mut a, config) = app("save");
    let (moves, switch) = propose_both(&mut a);
    let before = std::fs::read(&config).unwrap();
    let stamp = std::fs::metadata(&config).unwrap().modified().unwrap();
    a.apply(&Action::AssistantView { id: moves }).unwrap();
    a.apply(&Action::AssistantApprove { id: moves }).unwrap();
    assert_eq!(
        std::fs::read(&config).unwrap(),
        before,
        "approved, not saved"
    );
    assert_eq!(
        std::fs::metadata(&config).unwrap().modified().unwrap(),
        stamp
    );
    assert!(a.mods.changes() > 0, "the change waits for Save");
    // The second proposal went stale by the first one's moves: dismissing it is fine.
    a.apply(&Action::AssistantDismiss { id: switch }).unwrap();
    assert_eq!(std::fs::read(&config).unwrap(), before);

    a.apply(&Action::Save).unwrap();
    assert_ne!(
        std::fs::read(&config).unwrap(),
        before,
        "Save is the player's press"
    );
}

#[test]
fn view_shows_the_mods_screen_and_the_first_mod() {
    let (mut a, _) = app("view");
    let (moves, _) = propose_both(&mut a);
    let start = order(&a);
    a.apply(&Action::AssistantView { id: moves }).unwrap();
    assert_eq!(a.screen, crate::layout::Screen::Mods);
    assert!(a.selected.is_some(), "a mod the proposal names is selected");
    assert_eq!(order(&a), start, "viewing changes nothing");
}
