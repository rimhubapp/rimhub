//! Redaction: what identifies the player is replaced before anything is shown in "What's
//! sent" or leaves the machine, and put back on the way in, so replies show real names.
//!
//! | Replaced | With |
//! |---|---|
//! | the game, Workshop and data folders | `<game>`, `<workshop>`, `<data>` |
//! | the home folder | `~` |
//! | the OS user name | `<user>` |
//! | Steam64 ids (`7656119` and 10 digits) | `<steamid>` (`<steamid2>` for a second one) |
//! | the Steam persona | `<player>` |
//! | save and colony names | `<save>` (`<save2>`, ...) |
//!
//! One pass over the text, so a replacement is never matched again, and the most specific
//! (longest) rule wins at each place. Mod package IDs and Workshop ids are public and stay.

use std::path::Path;

use serde_json::Value;

/// What to hide. Nothing here is read from the disk or the environment except by
/// [`Env::from_os`], so tests use made-up values.
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub home: Option<String>,
    pub user: Option<String>,
    pub game: Option<String>,
    pub workshop: Option<String>,
    pub data: Option<String>,
    pub persona: Vec<String>,
    /// Save names and colony names.
    pub saves: Vec<String>,
}

impl Env {
    /// The home folder and user name this process runs as.
    pub fn from_os() -> Env {
        let var = |names: &[&str]| {
            names
                .iter()
                .find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty()))
        };
        Env {
            home: var(&["USERPROFILE", "HOME"]),
            user: var(&["USERNAME", "USER"]),
            ..Env::default()
        }
    }

    /// What to hide for this window: the OS user, the game's folders, RimHub's data folder and
    /// the names of the saves read so far.
    pub fn of(app: &crate::app::App) -> Env {
        let mut env = Env::from_os();
        if let Some(game) = &app.game {
            env.game = Env::path(game.paths.game.as_deref());
            env.workshop = Env::path(game.paths.workshop.as_deref());
        }
        env.data = Env::path(
            crate::history::default_file()
                .as_deref()
                .and_then(Path::parent),
        );
        if let Some(read) = &app.saves.read {
            for save in &read.saves {
                for name in [&save.name, &save.file] {
                    if !name.is_empty() && !env.saves.contains(name) {
                        env.saves.push(name.clone());
                    }
                }
            }
        }
        env
    }

    pub fn path(path: Option<&Path>) -> Option<String> {
        path.map(|p| p.to_string_lossy().into_owned())
    }
}

/// The Steam persona names a Player.log mentions: after `persona name:`, `Steam user name:` or
/// `logged in as`, to the end of the line.
pub fn persona_from_log(log: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in log.lines() {
        let lower = line.to_ascii_lowercase();
        for key in ["persona name:", "steam user name:", "logged in as"] {
            if let Some(at) = lower.find(key) {
                let name = line[at + key.len()..].trim().trim_matches('"').trim();
                if !name.is_empty() && !found.iter().any(|f| f == name) {
                    found.push(name.to_owned());
                }
            }
        }
    }
    found
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    /// Matches anywhere.
    Text,
    /// Matches only as a whole word.
    Word,
}

#[derive(Clone, Debug)]
struct Rule {
    /// Lower case, as it is looked for.
    find: String,
    token: String,
    shape: Shape,
}

#[derive(Debug, Default)]
pub struct Redactor {
    rules: Vec<Rule>,
    /// Token and what it stands for, for putting back.
    table: Vec<(String, String)>,
    steam_ids: Vec<String>,
}

fn slash_forms(path: &str) -> Vec<String> {
    let path = path.trim_end_matches(['/', '\\']);
    let mut forms = vec![
        path.to_owned(),
        path.replace('\\', "/"),
        path.replace('/', "\\"),
        path.replace('/', "\\").replace('\\', "\\\\"),
    ];
    forms.sort();
    forms.dedup();
    forms
}

impl Redactor {
    pub fn new(env: &Env) -> Redactor {
        let mut r = Redactor::default();
        let mut path = |value: &Option<String>, token: &str| {
            if let Some(p) = value.as_deref().filter(|p| p.len() > 1) {
                for form in slash_forms(p) {
                    r.rules.push(Rule {
                        find: form.to_ascii_lowercase(),
                        token: token.into(),
                        shape: Shape::Text,
                    });
                }
                r.table
                    .push((token.into(), p.trim_end_matches(['/', '\\']).into()));
            }
        };
        path(&env.game, "<game>");
        path(&env.workshop, "<workshop>");
        path(&env.data, "<data>");
        path(&env.home, "~");
        let mut named = |names: &[String], one: &str, shape: Shape| {
            let mut n = 0;
            for name in names.iter().filter(|n| !n.is_empty()) {
                n += 1;
                let token = if n == 1 {
                    one.to_owned()
                } else {
                    format!("{}{n}>", one.trim_end_matches('>'))
                };
                r.rules.push(Rule {
                    find: name.to_ascii_lowercase(),
                    token: token.clone(),
                    shape,
                });
                r.table.push((token, name.clone()));
            }
        };
        named(
            &env.user.iter().cloned().collect::<Vec<_>>(),
            "<user>",
            Shape::Word,
        );
        named(&env.persona, "<player>", Shape::Text);
        named(&env.saves, "<save>", Shape::Text);
        // The longest first, so a folder inside the home folder wins over the home folder.
        r.rules
            .sort_by_key(|rule| std::cmp::Reverse(rule.find.len()));
        r
    }

    /// `text` with what identifies the player replaced.
    pub fn redact(&mut self, text: &str) -> String {
        let lower = text.to_ascii_lowercase();
        let (bytes, low) = (text.as_bytes(), lower.as_bytes());
        let mut out = String::with_capacity(text.len());
        let (mut i, mut kept) = (0, 0);
        'scan: while i < text.len() {
            if !text.is_char_boundary(i) {
                i += 1;
                continue;
            }
            if let Some(len) = steam_id_at(bytes, i) {
                let id = &text[i..i + len];
                let at = match self.steam_ids.iter().position(|s| s == id) {
                    Some(at) => at,
                    None => {
                        self.steam_ids.push(id.to_owned());
                        let n = self.steam_ids.len();
                        let token = if n == 1 {
                            "<steamid>".into()
                        } else {
                            format!("<steamid{n}>")
                        };
                        self.table.push((token, id.to_owned()));
                        n - 1
                    }
                };
                out.push_str(&text[kept..i]);
                out.push_str(&if at == 0 {
                    "<steamid>".into()
                } else {
                    format!("<steamid{}>", at + 1)
                });
                i += len;
                kept = i;
                continue;
            }
            for rule in &self.rules {
                let n = rule.find.len();
                if low[i..].starts_with(rule.find.as_bytes()) && text.is_char_boundary(i + n) {
                    if rule.shape == Shape::Word {
                        let before = text[..i].chars().next_back();
                        let after = text[i + n..].chars().next();
                        if before.is_some_and(char::is_alphanumeric)
                            || after.is_some_and(char::is_alphanumeric)
                        {
                            continue;
                        }
                    }
                    out.push_str(&text[kept..i]);
                    out.push_str(&rule.token);
                    i += n;
                    kept = i;
                    continue 'scan;
                }
            }
            i += 1;
        }
        out.push_str(&text[kept..]);
        out
    }

    /// Every string in `value` redacted (keys are left alone).
    pub fn redact_json(&mut self, value: &Value) -> Value {
        match value {
            Value::String(s) => Value::String(self.redact(s)),
            Value::Array(a) => Value::Array(a.iter().map(|v| self.redact_json(v)).collect()),
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, v)| (k.clone(), self.redact_json(v)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    /// `text` with the tokens turned back into what they stand for, for showing the player a
    /// reply. A `~` is only a token at the start of a path.
    pub fn restore(&self, text: &str) -> String {
        let mut tokens: Vec<&(String, String)> = self.table.iter().collect();
        tokens.sort_by_key(|(t, _)| std::cmp::Reverse(t.len()));
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        'scan: while i < text.len() {
            if !text.is_char_boundary(i) {
                i += 1;
                continue;
            }
            for (token, original) in &tokens {
                if text[i..].starts_with(token.as_str()) {
                    if token == "~" {
                        let path_start = !text[..i]
                            .chars()
                            .next_back()
                            .is_some_and(char::is_alphanumeric);
                        let path_goes_on = text[i + 1..].starts_with(['/', '\\']);
                        if !(path_start && path_goes_on) {
                            continue;
                        }
                    }
                    out.push_str(original);
                    i += token.len();
                    continue 'scan;
                }
            }
            let c = text[i..].chars().next().unwrap_or(' ');
            out.push(c);
            i += c.len_utf8();
        }
        out
    }
}

/// The length of a Steam64 id starting at `at`: `7656119` and ten more digits, not part of a
/// longer number.
fn steam_id_at(bytes: &[u8], at: usize) -> Option<usize> {
    const LEN: usize = 17;
    if at > 0 && bytes[at - 1].is_ascii_digit() {
        return None;
    }
    let id = bytes.get(at..at + LEN)?;
    (id.starts_with(b"7656119")
        && id.iter().all(u8::is_ascii_digit)
        && !bytes.get(at + LEN).is_some_and(u8::is_ascii_digit))
    .then_some(LEN)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn env() -> Env {
        Env {
            home: Some(r"C:\Users\madeup_user".into()),
            user: Some("madeup_user".into()),
            game: Some(r"D:\Games\MadeUp\RimWorld".into()),
            workshop: Some(r"D:\Games\MadeUp\steamapps\workshop\content\294100".into()),
            data: Some(r"C:\Users\madeup_user\AppData\LocalLow\Example\RimWorld".into()),
            persona: vec!["MadeUpPersona".into()],
            saves: vec!["Colony Foxglove".into(), "Autosave-7".into()],
        }
    }

    const ID: &str = "76561190000000001";

    #[test]
    fn the_home_folder_user_steam_id_persona_and_saves_are_replaced_in_paths_lines_and_json() {
        let mut r = Redactor::new(&env());
        assert_eq!(
            r.redact(r"Loading C:\Users\madeup_user\Documents\x.xml and c:/users/madeup_user/y"),
            r"Loading ~\Documents\x.xml and ~/y"
        );
        assert_eq!(
            r.redact(r"D:\Games\MadeUp\RimWorld\Mods\Core and D:/Games/MadeUp/RimWorld/Data"),
            r"<game>\Mods\Core and <game>/Data"
        );
        assert_eq!(
            r.redact(r"D:\Games\MadeUp\steamapps\workshop\content\294100\123456 in C:\Users\madeup_user\AppData\LocalLow\Example\RimWorld\Player.log"),
            r"<workshop>\123456 in <data>\Player.log"
        );
        assert_eq!(
            r.redact(&format!(
                "Steam user {ID} (MadeUpPersona) saved Colony Foxglove as Autosave-7"
            )),
            "Steam user <steamid> (<player>) saved <save> as <save2>"
        );
        assert_eq!(
            r.redact("owner is madeup_user, not madeup_users"),
            "owner is <user>, not madeup_users"
        );
        // A second Steam id gets its own token; a longer number is not an id.
        assert_eq!(
            r.redact("76561190000000002 and 76561190000000001 and 176561190000000001"),
            "<steamid2> and <steamid> and 176561190000000001"
        );
        // JSON: strings anywhere, including doubled backslashes in serialized text.
        let value = json!({ "path": r"C:\Users\madeup_user\x", "list": [ID, {"who": "MadeUpPersona"}], "n": 3 });
        let red = r.redact_json(&value);
        assert_eq!(
            red,
            json!({ "path": r"~\x", "list": ["<steamid>", {"who": "<player>"}], "n": 3 })
        );
        assert_eq!(
            r.redact(&value.to_string()),
            red.to_string(),
            "serialized JSON, with its escaped backslashes"
        );
    }

    #[test]
    fn redaction_round_trips_and_keeps_package_ids() {
        let mut r = Redactor::new(&env());
        let text = format!(
            "Mod brrainz.harmony (2009463077) failed in C:\\Users\\madeup_user\\Mods\\x for madeup_user, persona MadeUpPersona, id {ID}, save Colony Foxglove, in D:\\Games\\MadeUp\\RimWorld\\Mods"
        );
        let red = r.redact(&text);
        assert!(red.contains("brrainz.harmony") && red.contains("2009463077"));
        for secret in [
            "madeup_user",
            "MadeUpPersona",
            ID,
            "Colony Foxglove",
            "MadeUp",
        ] {
            assert!(!red.contains(secret), "{secret} in {red}");
        }
        assert_eq!(r.restore(&red), text);
        // A tilde that isn't a path start stays a tilde.
        assert_eq!(
            r.restore("about ~5 mods, ~\\x"),
            "about ~5 mods, C:\\Users\\madeup_user\\x"
        );
        // Unicode text passes through.
        assert_eq!(r.redact("Größe — 名前 madeup_user"), "Größe — 名前 <user>");
    }

    #[test]
    fn the_persona_is_found_in_a_log() {
        let log =
            "Loading\n[Steam] Steam persona name: MadeUpPersona\nElse\nlogged in as \"Other\"";
        assert_eq!(persona_from_log(log), vec!["MadeUpPersona", "Other"]);
    }
}
