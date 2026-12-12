//! The skills the assistant ships with (`assets/assistant/skills/*.md`, English only). Each is
//! short markdown with a front-matter block (`name`, `when`). The model sees the index in its
//! system prompt and fetches a body with `read_skill`. The files are compiled in, so the tool
//! reads no disk.

use serde_json::{Value, json};

/// Every skill file: adding a skill is one line here. The index file is first; the prompt's
/// index is generated from the others' front matter.
const FILES: [&str; 13] = [
    include_str!("../../assets/assistant/skills/index.md"),
    include_str!("../../assets/assistant/skills/reading-player-log.md"),
    include_str!("../../assets/assistant/skills/load-order.md"),
    include_str!("../../assets/assistant/skills/xml-patching.md"),
    include_str!("../../assets/assistant/skills/mod-structure.md"),
    include_str!("../../assets/assistant/skills/common-conflicts.md"),
    include_str!("../../assets/assistant/skills/triage.md"),
    include_str!("../../assets/assistant/skills/rimhub-tools.md"),
    include_str!("../../assets/assistant/skills/debugging-errors.md"),
    include_str!("../../assets/assistant/skills/performance.md"),
    include_str!("../../assets/assistant/skills/save-safety.md"),
    include_str!("../../assets/assistant/skills/updating-and-versions.md"),
    include_str!("../../assets/assistant/skills/using-rimhub.md"),
];

pub struct Skill {
    pub name: &'static str,
    pub when: &'static str,
    pub body: &'static str,
}

/// Splits `---\nname: x\nwhen: y\n---\nbody`. None if the block is missing or incomplete.
fn parse(text: &'static str) -> Option<Skill> {
    let rest = text.strip_prefix("---")?.trim_start_matches(['\r', '\n']);
    let (head, body) = rest.split_once("\n---")?;
    let (mut name, mut when) = (None, None);
    for line in head.lines() {
        match line.split_once(':') {
            Some(("name", v)) => name = Some(v.trim()),
            Some(("when", v)) => when = Some(v.trim()),
            _ => {}
        }
    }
    let (name, when) = (name?, when?);
    if name.is_empty() || when.is_empty() {
        return None;
    }
    Some(Skill {
        name,
        when,
        body: body.trim_start_matches(['\r', '\n']),
    })
}

/// All skills whose front matter parses.
pub fn all() -> Vec<Skill> {
    FILES.iter().filter_map(|t| parse(t)).collect()
}

pub fn get(name: &str) -> Option<Skill> {
    all().into_iter().find(|s| s.name == name.trim())
}

/// The skills index for the system prompt, generated from the front matter: one line to a
/// skill.
pub fn index() -> String {
    all()
        .iter()
        .filter(|s| s.name != "index")
        .map(|s| format!("- `{}`: {}", s.name, s.when))
        .collect::<Vec<_>>()
        .join("\n")
}

const SYSTEM: &str = include_str!("../../assets/assistant/system.md");
const MARKER: &str = "{{skills_index}}";

/// `system.md` with the generated index where the marker is.
pub fn system_prompt() -> String {
    SYSTEM.replace(MARKER, &index())
}

/// `read_skill{name}`.
pub fn read(args: &Value) -> Result<Value, String> {
    let name = args
        .get("name")
        .and_then(Value::as_str)
        .ok_or("`name` must be a skill's name")?;
    match get(name) {
        Some(s) => Ok(json!({ "name": s.name, "when": s.when, "skill": s.body.trim() })),
        None => Err(format!(
            "No skill is named {name:?}. Skills: {}",
            all().iter().map(|s| s.name).collect::<Vec<_>>().join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_has_front_matter_and_the_index_lists_all() {
        let skills = all();
        assert_eq!(
            skills.len(),
            FILES.len(),
            "a skill's front matter is broken"
        );
        let index = index();
        for s in skills.iter().filter(|s| s.name != "index") {
            assert!(
                index.contains(&format!("`{}`", s.name)),
                "the index misses {}",
                s.name
            );
            assert!(!s.body.trim().is_empty(), "{} is empty", s.name);
        }
    }

    #[test]
    fn index_md_and_the_array_agree() {
        let listed: std::collections::BTreeSet<String> = get("index")
            .unwrap()
            .body
            .lines()
            .filter_map(|l| l.strip_prefix("- `")?.split('`').next().map(str::to_owned))
            .collect();
        let known: std::collections::BTreeSet<String> = all()
            .iter()
            .filter(|s| s.name != "index")
            .map(|s| s.name.to_owned())
            .collect();
        assert_eq!(listed, known);
    }

    #[test]
    fn the_system_prompt_has_the_index_and_no_markers() {
        let p = system_prompt();
        assert!(!p.contains("{{"), "a marker was left in the prompt");
        assert!(SYSTEM.contains(MARKER), "system.md lost its marker");
        for s in all().iter().filter(|s| s.name != "index") {
            assert!(
                p.contains(&format!("`{}`", s.name)),
                "{} is not in the prompt",
                s.name
            );
        }
    }

    #[test]
    fn every_file_on_disk_is_compiled_in() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/assistant/skills");
        let on_disk = std::fs::read_dir(dir)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|x| x == "md")
            })
            .count();
        assert_eq!(on_disk, FILES.len());
    }

    #[test]
    fn read_skill_returns_a_body_or_lists_the_names() {
        let ok = read(&json!({ "name": "triage" })).unwrap();
        assert!(ok["skill"].as_str().unwrap().contains("Triage"));
        let err = read(&json!({ "name": "nope" })).unwrap_err();
        assert!(err.contains("triage") && err.contains("load-order"));
        assert!(read(&json!({})).is_err());
    }
}
