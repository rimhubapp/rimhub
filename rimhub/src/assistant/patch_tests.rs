//! A8's tests: a patch is checked before it is offered, written only into RimHub's own local
//! mod, never over a mod the player made, and taken back byte for byte. Every test works in a
//! temporary folder; nothing here touches a real game.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rimstack_core::rimworld::paths::Paths;
use serde_json::json;

use super::patch::{self, MOD_FOLDER};
use super::proposals::Status;
use super::tools::call_now;
use crate::app::{Action, App};
use crate::game::Game;
use crate::model::{Mods, Side};

const GOOD: &str = "<Patch>\n  <Operation Class=\"PatchOperationReplace\" MayRequire=\"test.target\">\n    <xpath>Defs/ThingDef[defName=\"Thing\"]/label</xpath>\n    <value><label>thing</label></value>\n  </Operation>\n</Patch>\n";

struct Fixture {
    _temp: tempfile::TempDir,
    app: App,
    mods: PathBuf,
    own: PathBuf,
    config: PathBuf,
}

/// A made-up game folder with one local mod to patch, and RimHub's own folder beside it.
fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let paths = Paths {
        game: Some(temp.path().join("RimWorld")),
        config: Some(temp.path().join("Settings")),
        game_version: Some("1.6".into()),
        ..Default::default()
    };
    let mods = paths.local_mods().unwrap();
    let target = mods.join("TargetMod/About");
    fs::create_dir_all(&target).unwrap();
    fs::write(
        target.join("About.xml"),
        "<ModMetaData><name>Target mod</name><packageId>test.target</packageId></ModMetaData>",
    )
    .unwrap();
    fs::create_dir_all(temp.path().join("RimWorld/Data")).unwrap();
    let config = paths.mods_config().unwrap();
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, "<ModsConfigData><activeMods/></ModsConfigData>").unwrap();
    let game = Game::load(temp.path().to_path_buf(), &paths).unwrap();
    let mut app = App::with(
        Mods::new(game.library.active.clone(), game.library.inactive.clone()),
        "patch",
    );
    app.game = Some(game);
    let own = temp.path().join("own");
    app.mod_settings.own = Some(own.clone());
    Fixture {
        mods,
        own,
        config,
        app,
        _temp: temp,
    }
}

fn propose(app: &mut App, file: &str, xml: &str) -> Result<u64, String> {
    call_now(
        app,
        "propose_patch",
        &json!({ "target_mod": "Target mod", "file": file, "xml": xml, "title": "Fix it" }),
    )
    .map(|v| v["proposal"].as_u64().unwrap())
}

fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                found.push((
                    p.strip_prefix(dir)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                    fs::read(&p).unwrap(),
                ));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn a_bad_patch_is_refused_before_it_is_offered() {
    let mut f = fixture();
    let refused = |app: &mut App, xml: &str, says: &str| {
        let why = propose(app, "x.xml", xml).unwrap_err();
        assert!(why.contains(says), "{xml:?} -> {why}");
    };
    refused(
        &mut f.app,
        "<Patch><Operation Class=\"PatchOperationAdd\">",
        "well-formed",
    );
    refused(&mut f.app, "", "empty");
    refused(&mut f.app, "<Defs/>", "<Patch>");
    refused(&mut f.app, "<Patch><Other/></Patch>", "<Operation>");
    refused(&mut f.app, "<Patch/>", "no <Operation>");
    refused(
        &mut f.app,
        "<Patch><Operation Class=\"Evil.Thing\"/></Patch>",
        "not a vanilla",
    );
    refused(&mut f.app, "<Patch><Operation/></Patch>", "needs a Class");
    // An unknown class hidden in a sequence or a match is found too.
    refused(
        &mut f.app,
        "<Patch><Operation Class=\"PatchOperationSequence\"><operations><li Class=\"PatchOperationAdd\"/><li Class=\"Mod.Custom\"/></operations></Operation></Patch>",
        "Mod.Custom",
    );
    refused(
        &mut f.app,
        "<Patch><Operation Class=\"PatchOperationConditional\"><match Class=\"Nope\"/></Operation></Patch>",
        "Nope",
    );
    // A doctype (entity tricks) is not XML RimHub accepts.
    refused(
        &mut f.app,
        "<!DOCTYPE Patch [<!ENTITY a \"b\">]><Patch><Operation Class=\"PatchOperationAdd\"/></Patch>",
        "well-formed",
    );
    let big = format!(
        "<Patch><Operation Class=\"PatchOperationAdd\"><value>{}</value></Operation></Patch>",
        "a".repeat(patch::MAX_BYTES)
    );
    refused(&mut f.app, &big, "most");
    let unknown = call_now(
        &mut f.app,
        "propose_patch",
        &json!({ "target_mod": "No such mod", "xml": GOOD }),
    );
    assert!(unknown.unwrap_err().contains("No mod is named"));
    assert!(f.app.assistant.proposals.is_empty());
    assert!(
        !f.mods.join(MOD_FOLDER).exists(),
        "a proposal writes nothing"
    );
    // Every vanilla class passes on its own.
    for class in patch::OPERATIONS {
        patch::validate(&format!("<Patch><Operation Class=\"{class}\"/></Patch>")).unwrap();
    }
    patch::validate(GOOD).unwrap();
}

#[test]
fn file_names_are_cleaned_to_one_plain_file() {
    for (raw, want) in [
        ("Fix.xml", "Fix.xml"),
        ("Fix", "Fix.xml"),
        ("FIX.XML", "FIX.xml"),
        ("../../Other Mod/evil.xml", "evil.xml"),
        ("..\\..\\evil.xml", "evil.xml"),
        ("a b:c*d?.xml", "a_b_c_d.xml"),
        ("..", "test_target.xml"),
        ("", "test_target.xml"),
        ("CON", "patch-CON.xml"),
        ("com1.xml", "patch-com1.xml"),
        ("naïve.xml", "na_ve.xml"),
    ] {
        assert_eq!(patch::clean_file(raw, "test.target"), want, "{raw:?}");
    }
    let long = patch::clean_file(&"a".repeat(300), "");
    assert_eq!(long.len(), 64);
    for raw in [
        "/etc/x",
        "a/../b",
        "C:\\x\\y.xml",
        "\u{202e}x.xml",
        "x.xml.xml",
        ".xml",
    ] {
        let name = patch::clean_file(raw, "");
        let stem = name.strip_suffix(".xml").unwrap();
        assert!(
            !stem.is_empty()
                && stem
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
            "{raw:?} -> {name}"
        );
    }
}

#[test]
fn a_proposal_shows_where_the_file_goes_without_the_players_folders_and_writes_nothing() {
    let mut f = fixture();
    let before = tree(f.mods.parent().unwrap());
    let id = propose(&mut f.app, "../Fix.xml", GOOD).unwrap();
    let card = f.app.assistant.get(id).unwrap().patch.clone().unwrap();
    assert_eq!(card.file, "Fix.xml");
    assert_eq!(card.target, "Target mod");
    let temp = f.mods.to_string_lossy().to_string();
    assert!(!card.dest.contains(&temp), "{}", card.dest);
    assert!(card.dest.starts_with("<game>"), "{}", card.dest);
    assert!(
        card.dest.ends_with("RimHub Patches/Patches/Fix.xml")
            || card.dest.ends_with("RimHub Patches\\Patches\\Fix.xml")
    );
    assert_eq!(tree(f.mods.parent().unwrap()), before);
    // An unguarded patch is warned about; a guarded one is not.
    let v = call_now(
        &mut f.app,
        "propose_patch",
        &json!({ "target_mod": "test.target", "xml": "<Patch><Operation Class=\"PatchOperationRemove\"><xpath>/x</xpath></Operation></Patch>" }),
    )
    .unwrap();
    assert_eq!(v["warnings"].as_array().unwrap().len(), 1);
}

#[test]
fn approving_writes_the_local_mod_and_nothing_else_and_offers_to_turn_it_on() {
    let mut f = fixture();
    let target_before = tree(&f.mods.join("TargetMod"));
    let config_before = fs::read(&f.config).unwrap();
    let id = propose(&mut f.app, "Fix.xml", GOOD).unwrap();
    f.app.apply(&Action::AssistantApprove { id }).unwrap();

    let ours = f.mods.join(MOD_FOLDER);
    assert_eq!(
        fs::read_to_string(ours.join("Patches/Fix.xml")).unwrap(),
        GOOD
    );
    let about = fs::read_to_string(ours.join("About/About.xml")).unwrap();
    assert!(about.contains("<packageId>rimhub.patches</packageId>"));
    assert!(about.contains("<li>1.6</li>"));
    assert!(about.contains("RimHub"));
    assert!(
        ours.join("About").read_dir().unwrap().count() >= 2,
        "a marker too"
    );
    // The target mod and ModsConfig.xml are untouched; the folder holds only what was listed.
    assert_eq!(tree(&f.mods.join("TargetMod")), target_before);
    assert_eq!(fs::read(&f.config).unwrap(), config_before);
    let names: Vec<String> = tree(&ours).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(names.contains(&"Patches/Fix.xml".into()));

    assert_eq!(f.app.assistant.get(id).unwrap().status, Status::Approved);
    let entry = f.app.history.kept.journal.last().unwrap();
    assert_eq!(entry.kind, patch::JOURNAL);
    assert!(f.app.history.takes_back(entry));
    // The mod appeared and was turned on in the draft; Save is still the player's.
    let uid = f.app.find("rimhub.patches").expect("the new mod is listed");
    assert_eq!(f.app.mods.place(uid).unwrap().0, Side::Active);
    assert_eq!(fs::read(&f.config).unwrap(), config_before);
    assert!(
        f.app.notice.contains("turned the mod on"),
        "{}",
        f.app.notice
    );
    assert_eq!(
        f.app.apply(&Action::AssistantApprove { id }),
        Err("That proposal was already approved".into())
    );
}

#[test]
fn write_only_leaves_the_mod_off() {
    let mut f = fixture();
    let id = propose(&mut f.app, "Fix.xml", GOOD).unwrap();
    f.app.apply(&Action::AssistantApproveOnly { id }).unwrap();
    assert!(f.mods.join(MOD_FOLDER).join("Patches/Fix.xml").is_file());
    let uid = f.app.find("rimhub.patches").unwrap();
    assert_eq!(f.app.mods.place(uid).unwrap().0, Side::Inactive);
}

#[test]
fn a_folder_of_that_name_that_rimhub_did_not_make_is_never_written_into() {
    let mut f = fixture();
    let theirs = f.mods.join(MOD_FOLDER);
    fs::create_dir_all(theirs.join("About")).unwrap();
    fs::write(
        theirs.join("About/About.xml"),
        "<ModMetaData><name>RimHub Patches</name><packageId>someone.else</packageId></ModMetaData>",
    )
    .unwrap();
    let before = tree(&theirs);
    let id = propose(&mut f.app, "Fix.xml", GOOD).unwrap();
    let why = f.app.apply(&Action::AssistantApprove { id }).unwrap_err();
    assert!(why.contains("RimHub didn't make it"), "{why}");
    assert_eq!(tree(&theirs), before);
    assert_eq!(f.app.assistant.get(id).unwrap().status, Status::Pending);
    assert!(f.app.history.kept.journal.is_empty());

    // A bare folder with no About at all is not ours either.
    fs::remove_dir_all(&theirs).unwrap();
    fs::create_dir_all(theirs.join("Patches")).unwrap();
    fs::write(theirs.join("Patches/Mine.xml"), "mine").unwrap();
    assert!(f.app.apply(&Action::AssistantApprove { id }).is_err());
    assert_eq!(tree(&theirs).len(), 1);

    // RimHub's package ID alone is not proof: only the marker file is.
    fs::remove_dir_all(&theirs).unwrap();
    fs::create_dir_all(theirs.join("About")).unwrap();
    fs::write(
        theirs.join("About/About.xml"),
        "<ModMetaData><packageId>rimhub.patches</packageId></ModMetaData>",
    )
    .unwrap();
    assert!(f.app.apply(&Action::AssistantApprove { id }).is_err());
    assert!(!theirs.join("Patches").exists());
    fs::write(theirs.join("About/RimHubPatches.marker"), "x").unwrap();
    f.app.apply(&Action::AssistantApprove { id }).unwrap();
    assert!(theirs.join("Patches/Fix.xml").is_file());
}

#[test]
fn a_file_name_cannot_reach_another_mods_folder() {
    let mut f = fixture();
    let target_before = tree(&f.mods.join("TargetMod"));
    let id = propose(&mut f.app, "../TargetMod/About/About.xml", GOOD).unwrap();
    f.app.apply(&Action::AssistantApprove { id }).unwrap();
    assert_eq!(tree(&f.mods.join("TargetMod")), target_before);
    assert!(f.mods.join(MOD_FOLDER).join("Patches/About.xml").is_file());
    // The writer cleans the name itself, whatever a job holds.
    let job = patch::Job {
        mods_dir: f.mods.clone(),
        own: Some(f.own.clone()),
        file: "../../escape.xml".into(),
        xml: GOOD.into(),
        version: "1.6".into(),
    };
    patch::write(&job).unwrap();
    assert!(f.mods.join(MOD_FOLDER).join("Patches/escape.xml").is_file());
    assert!(!f.mods.join("escape.xml").exists());
    assert!(!f.mods.parent().unwrap().join("escape.xml").exists());
}

#[test]
fn taking_back_deletes_a_new_file_and_restores_an_overwritten_one_byte_for_byte() {
    let mut f = fixture();
    let first = "<Patch>\r\n<Operation Class=\"PatchOperationRemove\"><xpath>/é</xpath></Operation>\r\n</Patch>";
    let file = f.mods.join(MOD_FOLDER).join("Patches/Fix.xml");

    let one = propose(&mut f.app, "Fix.xml", first).unwrap();
    f.app
        .apply(&Action::AssistantApproveOnly { id: one })
        .unwrap();
    let new_entry = f.app.history.kept.journal.last().unwrap().id;
    let two = propose(&mut f.app, "Fix.xml", GOOD).unwrap();
    f.app
        .apply(&Action::AssistantApproveOnly { id: two })
        .unwrap();
    let over_entry = f.app.history.kept.journal.last().unwrap().id;
    assert_eq!(fs::read(&file).unwrap(), GOOD.as_bytes());

    f.app
        .apply(&Action::HistoryTakeBack { id: over_entry })
        .unwrap();
    assert_eq!(fs::read(&file).unwrap(), first.as_bytes(), "byte for byte");
    f.app
        .apply(&Action::HistoryTakeBack { id: new_entry })
        .unwrap();
    assert!(!file.exists(), "a new file is deleted");
    assert!(f.mods.join(MOD_FOLDER).join("About/About.xml").is_file());
    assert!(f.app.history.entry(new_entry).unwrap().taken_back);
    assert!(
        f.app
            .apply(&Action::HistoryTakeBack { id: new_entry })
            .is_err(),
        "only once"
    );
}

#[test]
fn a_file_changed_after_it_was_written_is_not_taken_back() {
    let mut f = fixture();
    let id = propose(&mut f.app, "Fix.xml", GOOD).unwrap();
    f.app.apply(&Action::AssistantApproveOnly { id }).unwrap();
    let entry = f.app.history.kept.journal.last().unwrap().id;
    let file = f.mods.join(MOD_FOLDER).join("Patches/Fix.xml");
    fs::write(&file, "edited by hand").unwrap();
    let why = f
        .app
        .apply(&Action::HistoryTakeBack { id: entry })
        .unwrap_err();
    assert!(why.contains("changed"), "{why}");
    assert_eq!(fs::read(&file).unwrap(), b"edited by hand");
    assert!(!f.app.history.entry(entry).unwrap().taken_back);

    // A journal edited to point out of Patches/ is refused.
    let mut bad = f.app.history.entry(entry).unwrap().undo.clone();
    bad["file"] = json!("../About/About.xml");
    assert!(patch::undo(Some(&f.own), &bad).is_err());
}

#[test]
fn a_replaced_file_is_kept_first_and_a_refused_backup_changes_nothing() {
    let f = fixture();
    let job = |xml: &str, own: Option<PathBuf>| patch::Job {
        mods_dir: f.mods.clone(),
        own,
        file: "Fix.xml".into(),
        xml: xml.into(),
        version: "1.6".into(),
    };
    patch::write(&job("old", Some(f.own.clone()))).unwrap();
    // Nowhere to keep the old file: the file stays as it is.
    assert!(patch::write(&job("new", None)).is_err());
    let file = f.mods.join(MOD_FOLDER).join("Patches/Fix.xml");
    assert_eq!(fs::read(&file).unwrap(), b"old");
    let done = patch::write(&job("new", Some(f.own.clone()))).unwrap();
    let kept = tree(&f.own);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].1, b"old");
    assert!(done.what.contains("Fix.xml"));
}

#[test]
fn the_write_runs_on_a_worker_when_there_is_a_window() {
    let mut f = fixture();
    f.app.waker = Some(Arc::new(|| {}));
    let id = propose(&mut f.app, "Fix.xml", GOOD).unwrap();
    f.app.apply(&Action::AssistantApprove { id }).unwrap();
    assert!(patch::busy(&f.app));
    assert_eq!(
        f.app.apply(&Action::AssistantApprove { id }),
        Err("Still writing a patch".into())
    );
    assert_eq!(f.app.assistant.get(id).unwrap().status, Status::Pending);
    let start = Instant::now();
    while !patch::poll(&mut f.app) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the worker answers"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(f.mods.join(MOD_FOLDER).join("Patches/Fix.xml").is_file());
    assert_eq!(f.app.assistant.get(id).unwrap().status, Status::Approved);
}

#[test]
fn only_the_mods_folder_of_the_game_is_ever_used() {
    let f = fixture();
    let job = patch::Job {
        mods_dir: f.mods.join("missing"),
        own: Some(f.own.clone()),
        file: "Fix.xml".into(),
        xml: GOOD.into(),
        version: "1.6".into(),
    };
    assert!(patch::write(&job).is_err());
    assert!(!f.mods.join("missing").exists());
}

#[test]
fn the_content_names_propose_patch_exactly_where_the_tool_exists() {
    use super::skills;
    let tools: Vec<&str> = super::tools::list().iter().map(|t| t.name).collect();
    assert!(tools.contains(&"propose_patch"));
    let mut texts: Vec<(String, String)> = skills::all()
        .iter()
        .map(|s| (s.name.to_owned(), s.body.to_owned()))
        .collect();
    texts.push(("system".into(), skills::system_prompt()));
    for (name, text) in &texts {
        // Every propose_* the content names is a tool that exists, and no text still says the
        // patch tool is missing.
        for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
            if word.starts_with("propose_") {
                assert!(tools.contains(&word), "{name} names {word}");
            }
        }
        assert!(!text.contains("no patch tool"), "{name}");
        assert!(!text.contains("cannot install patches"), "{name}");
    }
    for want in [
        "system",
        "xml-patching",
        "rimhub-tools",
        "triage",
        "mod-structure",
        "common-conflicts",
        "using-rimhub",
        "index",
    ] {
        let text = &texts.iter().find(|(n, _)| n == want).unwrap().1;
        assert!(text.contains("propose_patch"), "{want}");
    }
    let xml = &texts.iter().find(|(n, _)| n == "xml-patching").unwrap().1;
    assert!(xml.contains("RimHub Patches"));
}

#[test]
fn an_xml_declaration_of_another_encoding_is_refused() {
    let patch_with =
        |decl: &str| format!("{decl}<Patch><Operation Class=\"PatchOperationRemove\"/></Patch>");
    for bad in [
        "<?xml version=\"1.0\" encoding=\"utf-16\"?>",
        "<?xml version='1.0' encoding='ISO-8859-1'?>",
    ] {
        let why = patch::validate(&patch_with(bad)).unwrap_err();
        assert!(why.contains("UTF-8"), "{why}");
    }
    patch::validate(&patch_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>")).unwrap();
    patch::validate(&patch_with("<?xml version=\"1.0\"?>")).unwrap();
}

#[test]
fn the_card_says_when_it_replaces_a_file_and_approval_checks_again() {
    let mut f = fixture();
    let first = propose(&mut f.app, "Fix.xml", GOOD).unwrap();
    assert!(
        !f.app
            .assistant
            .get(first)
            .unwrap()
            .patch
            .as_ref()
            .unwrap()
            .replaces
    );
    // A file of that name appears (any case) after the card was made.
    let other = propose(&mut f.app, "Other.xml", GOOD).unwrap();
    f.app
        .apply(&Action::AssistantApproveOnly { id: other })
        .unwrap();
    let patches = f.mods.join(MOD_FOLDER).join("Patches");
    fs::write(patches.join("FIX.xml"), "theirs").unwrap();
    let why = f
        .app
        .apply(&Action::AssistantApproveOnly { id: first })
        .unwrap_err();
    assert!(why.contains("would be replaced"), "{why}");
    assert!(
        f.app
            .assistant
            .get(first)
            .unwrap()
            .patch
            .as_ref()
            .unwrap()
            .replaces
    );
    assert_eq!(fs::read(patches.join("FIX.xml")).unwrap(), b"theirs");
    // Seen again, it is a choice the player made: approve replaces it, keeping the old bytes.
    f.app
        .apply(&Action::AssistantApproveOnly { id: first })
        .unwrap();
    assert_eq!(fs::read(patches.join("FIX.xml")).unwrap(), GOOD.as_bytes());
    // A new card for the same name says so from the start.
    let second = propose(&mut f.app, "fix", GOOD).unwrap();
    assert!(
        f.app
            .assistant
            .get(second)
            .unwrap()
            .patch
            .as_ref()
            .unwrap()
            .replaces
    );
}

#[test]
fn rimhubs_own_about_gains_the_games_version() {
    let f = fixture();
    let job = |version: &str| patch::Job {
        mods_dir: f.mods.clone(),
        own: Some(f.own.clone()),
        file: "A.xml".into(),
        xml: GOOD.into(),
        version: version.into(),
    };
    patch::write(&job("1.5")).unwrap();
    patch::write(&job("1.6")).unwrap();
    patch::write(&job("1.6")).unwrap();
    let about = fs::read_to_string(f.mods.join(MOD_FOLDER).join("About/About.xml")).unwrap();
    assert_eq!(about.matches("<li>1.5</li>").count(), 1, "{about}");
    assert_eq!(about.matches("<li>1.6</li>").count(), 1, "{about}");
    assert!(about.contains("rimhub.patches"));
}

#[test]
fn backups_are_pruned_and_a_used_one_is_deleted() {
    let f = fixture();
    let job = |xml: &str| patch::Job {
        mods_dir: f.mods.clone(),
        own: Some(f.own.clone()),
        file: "A.xml".into(),
        xml: xml.into(),
        version: "1.6".into(),
    };
    patch::write(&job("v0")).unwrap();
    let mut last = None;
    for n in 1..=60 {
        last = Some(patch::write(&job(&format!("v{n}"))).unwrap());
    }
    let sets = fs::read_dir(f.own.join("assistant-patches/backups"))
        .unwrap()
        .count();
    assert_eq!(sets, 50);
    patch::undo(Some(&f.own), &last.unwrap().undo).unwrap();
    let sets = fs::read_dir(f.own.join("assistant-patches/backups"))
        .unwrap()
        .count();
    assert_eq!(sets, 49, "the set a restore used is deleted");
}

#[test]
fn dismissing_is_refused_while_the_write_runs() {
    let mut f = fixture();
    f.app.waker = Some(Arc::new(|| {}));
    let id = propose(&mut f.app, "Fix.xml", GOOD).unwrap();
    f.app.apply(&Action::AssistantApprove { id }).unwrap();
    assert!(patch::writing(&f.app, id));
    let why = f.app.apply(&Action::AssistantDismiss { id }).unwrap_err();
    assert!(why.contains("being written"), "{why}");
    let start = Instant::now();
    while !patch::poll(&mut f.app) {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(f.app.assistant.get(id).unwrap().status, Status::Approved);
}

#[test]
fn a_mods_folder_that_is_a_link_is_followed_once() {
    let f = fixture();
    let real = f.mods.parent().unwrap().join("RealMods");
    fs::rename(&f.mods, &real).unwrap();
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_dir(&real, &f.mods);
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&real, &f.mods);
    if linked.is_err() {
        return; // no right to make links here
    }
    let job = patch::Job {
        mods_dir: f.mods.clone(),
        own: Some(f.own.clone()),
        file: "A.xml".into(),
        xml: GOOD.into(),
        version: "1.6".into(),
    };
    patch::write(&job).unwrap();
    assert!(real.join(MOD_FOLDER).join("Patches/A.xml").is_file());
    // A link below it is still refused.
    let outside = f.mods.parent().unwrap().join("Outside");
    fs::create_dir_all(&outside).unwrap();
    fs::remove_dir_all(real.join(MOD_FOLDER).join("Patches")).unwrap();
    #[cfg(windows)]
    let below = std::os::windows::fs::symlink_dir(&outside, real.join(MOD_FOLDER).join("Patches"));
    #[cfg(unix)]
    let below = std::os::unix::fs::symlink(&outside, real.join(MOD_FOLDER).join("Patches"));
    if below.is_ok() {
        assert!(patch::write(&job).is_err());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    }
}
