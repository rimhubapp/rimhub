//! A1's tests: the tool classes, the bounds on file reads, `find_def` and `log_errors`.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use super::files;
use super::tools::*;
use crate::app::{Action, App};
use crate::model::Side;

/// A directory link: a symlink on Unix, a junction on Windows (which needs no privilege).
fn link(at: &Path, to: &Path) -> bool {
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(at)
            .arg(to)
            .output()
            .is_ok_and(|o| o.status.success())
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(to, at).is_ok()
    }
}

fn folder(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rimhub-ai-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn every_action_has_a_class_and_the_classes_are_what_the_spec_says() {
    // The exhaustive `match` in `class` is the real test (it won't compile otherwise); these
    // pin down the lines that matter.
    let of = |json: Value| class(&serde_json::from_value::<Action>(json).unwrap());
    assert_eq!(of(json!({"do": "select", "name": "x"})), Class::Ui);
    assert_eq!(
        of(json!({"do": "move_before", "name": "a", "before": "b"})),
        Class::Propose
    );
    assert_eq!(of(json!({"do": "sort"})), Class::Propose);
    for never in ["save", "play", "revert", "steam_cmd_install", "undo"] {
        assert_eq!(of(json!({ "do": never })), Class::Never, "{never}");
    }
    assert_eq!(
        of(json!({"do": "recycle_confirm", "dont_ask_again": false})),
        Class::Never
    );
}

#[test]
fn no_never_action_is_exposed() {
    let tools = list();
    let mut names: Vec<_> = tools.iter().map(|t| t.name).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), tools.len(), "tool names are unique");
    for t in &tools {
        if t.kind == Kind::Ui {
            let action: Action =
                serde_json::from_value(t.action.clone().expect("a ui tool names its action"))
                    .unwrap();
            assert_eq!(class(&action), Class::Ui, "{}", t.name);
        }
        assert!(
            !["save", "play", "undo", "recycle"]
                .iter()
                .any(|w| t.name.contains(w)),
            "{}",
            t.name
        );
    }
    // A `never` Action can't be reached by naming it.
    let mut app = App::demo();
    assert!(call_now(&mut app, "save", &json!({})).is_err());
    assert!(call_now(&mut app, "play", &json!({})).is_err());
    assert!(
        describe()
            .as_array()
            .is_some_and(|a| a.len() == tools.len())
    );
}

#[test]
fn read_mod_file_stays_in_the_mods_folder_and_pages() {
    let root = folder("read");
    let (mod_dir, outside) = (root.join("mod"), root.join("outside"));
    fs::create_dir_all(mod_dir.join("Defs")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.xml"), "<secret/>").unwrap();
    fs::write(root.join("neighbour.xml"), "<n/>").unwrap();
    fs::write(mod_dir.join("Defs/a.xml"), "<Defs/>").unwrap();
    fs::write(mod_dir.join("Defs/bin.xml"), b"<a>\0\0</a>").unwrap();
    fs::write(mod_dir.join("Defs/code.dll"), b"MZ").unwrap();
    let read = |rel: &str| files::read_page(&mod_dir, rel, 0, files::MAX_READ);

    assert_eq!(read("Defs/a.xml").unwrap().text, "<Defs/>");
    assert!(read("../neighbour.xml").is_err(), "..");
    assert!(read("Defs/../../neighbour.xml").is_err(), "inner ..");
    let absolute = outside.join("secret.xml");
    assert!(read(absolute.to_str().unwrap()).is_err(), "absolute");
    assert!(read("/etc/passwd.txt").is_err() && read("C:\\x.xml").is_err());
    assert!(read("Defs/bin.xml").is_err(), "binary content");
    assert!(read("Defs/code.dll").is_err(), "binary type");
    assert!(read("Defs/missing.xml").is_err());
    assert!(
        link(&mod_dir.join("Out"), &outside),
        "this platform can make a directory link"
    );
    assert!(read("Out/secret.xml").is_err(), "link out of the folder");
    // Even a link that points back inside is not followed.
    assert!(link(&mod_dir.join("Self"), &mod_dir.join("Defs")));
    assert!(read("Self/a.xml").is_err(), "link inside the folder");
    let listed = files::Files::Dir(mod_dir.clone())
        .list("**/*.xml")
        .unwrap()
        .0;
    assert!(
        listed
            .iter()
            .all(|p| !p.starts_with("Out/") && !p.starts_with("Self/"))
    );

    // Over 64 KB: a longer `len` is refused, and a big file comes in pages.
    assert!(files::read_page(&mod_dir, "Defs/a.xml", 0, files::MAX_READ + 1).is_err());
    let big = "é<line/>\n".repeat(30_000);
    fs::write(mod_dir.join("Defs/big.xml"), &big).unwrap();
    let (mut at, mut got, mut pages) = (0, String::new(), 0);
    loop {
        let page = files::read_page(&mod_dir, "Defs/big.xml", at, files::MAX_READ).unwrap();
        assert!(page.text.len() <= files::MAX_READ);
        got.push_str(&page.text);
        pages += 1;
        match page.next_from {
            Some(next) => at = next,
            None => break,
        }
    }
    assert!(pages >= 4);
    assert_eq!(
        got, big,
        "the pages join back into the file, at character boundaries"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn find_def_finds_a_def_and_its_patches_in_made_up_mods() {
    let root = folder("def");
    let write = |rel: &str, text: &str| {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write(
        "Guns/Defs/Guns.xml",
        "<Defs>\n  <ThingDef>\n    <defName>MadeUp_Revolver</defName>\n  </ThingDef>\n</Defs>",
    );
    write(
        "Guns/Defs/Other.xml",
        "<Defs><ThingDef><defName>MadeUp_Pistol</defName></ThingDef></Defs>",
    );
    write(
        "Patches/Patches/Tweak.xml",
        "<Patch>\n<Operation Class=\"PatchOperationReplace\">\n<xpath>Defs/ThingDef[defName=\"MadeUp_Revolver\"]/label</xpath>\n</Operation></Patch>",
    );
    write("Patches/Defs/Unrelated.xml", "<Defs/>");
    let guns = files::Files::Dir(root.join("Guns"))
        .find_def("MadeUp_Revolver", &mut files::DEF_BYTES.clone());
    assert_eq!(
        guns,
        vec![files::DefHit {
            file: "Defs/Guns.xml".into(),
            kind: "def",
            line: 3
        }]
    );
    let patches = files::Files::Dir(root.join("Patches"))
        .find_def("MadeUp_Revolver", &mut files::DEF_BYTES.clone());
    assert_eq!(patches.len(), 1);
    assert_eq!(
        (patches[0].kind, patches[0].file.as_str()),
        ("patch", "Patches/Tweak.xml")
    );

    // The demo's made-up mods define their own workbench; the tool names the mod.
    let mut app = App::demo();
    let uid = app.mods.list(Side::Active)[3];
    let name = app.mods.get(uid).unwrap().name.clone();
    let slug: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let def = format!("{slug}_Workbench");
    let said = call_now(&mut app, "find_def", &json!({ "def_name": def })).unwrap();
    let found = said["found"].as_array().unwrap();
    assert!(
        found
            .iter()
            .any(|f| f["mod"]["name"] == name && f["kind"] == "def"),
        "{said}"
    );
    let none = call_now(
        &mut app,
        "find_def",
        &json!({ "def_name": "NoSuchDef_Anywhere" }),
    )
    .unwrap();
    assert!(none["found"].as_array().unwrap().is_empty());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn log_errors_matches_the_log_screens_groups() {
    let mods: Vec<String> = ["Alpha Tools", "Beta Guns"].map(String::from).to_vec();
    let owners = mods
        .iter()
        .cloned()
        .map(crate::logs::Owner::made_up)
        .collect();
    let loaded = crate::logs::Loaded::read(
        crate::logs::Source::Sample {
            lines: 400,
            mods,
            active: Vec::new(),
        },
        owners,
    )
    .unwrap();
    let mut app = App::demo();
    assert!(
        call_now(&mut app, "log_errors", &json!({})).is_err(),
        "no log loaded yet"
    );
    app.logs.loaded = Some(std::sync::Arc::new(loaded));
    let log = app.logs.loaded.clone().unwrap();
    assert!(!log.groups.is_empty());

    let all = call_now(&mut app, "log_errors", &json!({})).unwrap();
    assert_eq!(all["groups_total"], log.groups.len());
    for (i, said) in all["groups"].as_array().unwrap().iter().enumerate() {
        assert_eq!(said["count"], log.groups[i].count);
        assert_eq!(said["title"], log.groups[i].title_and_detail().0);
        assert_eq!(said["line"], log.groups[i].line);
    }
    let one = call_now(&mut app, "log_errors", &json!({ "group": 0 })).unwrap();
    assert_eq!(one["head"], log.groups[0].head);
    assert_eq!(
        one["trace"].as_array().unwrap().len(),
        log.groups[0].trace.len().min(40)
    );
    assert!(call_now(&mut app, "log_errors", &json!({ "group": 9999 })).is_err());
    let lines = call_now(&mut app, "log_lines", &json!({ "from": 0, "to": 3 })).unwrap();
    assert_eq!(lines["lines"][0], log.line(0));
}

#[test]
fn listings_say_when_they_are_cut() {
    let mut app = App::demo();
    let first = call_now(&mut app, "list_mods", &json!({})).unwrap();
    assert_eq!(first["mods"].as_array().unwrap().len(), 60);
    assert_eq!(first["trimmed"], true);
    let order = call_now(&mut app, "load_order", &json!({ "from": 0, "len": 10 })).unwrap();
    assert_eq!(order["order"].as_array().unwrap().len(), 10);
    assert_eq!(order["next_from"], 10);
    let state = call_now(&mut app, "state", &json!({})).unwrap();
    assert!(state["active"].as_u64().unwrap_or(0) > 0, "{state}");
}
