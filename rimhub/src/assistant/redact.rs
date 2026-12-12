//! Redaction: what identifies the player is replaced before anything is shown in "What's
//! sent" or leaves the machine, and put back on the way in, so replies show real names.
//!
//! | Replaced | With |
//! |---|---|
//! | the game, Workshop and data folders | `<game>`, `<workshop>`, `<data>` |
//! | the home folder | `~` |
//! | the OS user name | `<user>` |
//! | Steam64 ids (`7656119` and 10 digits) | `<steamid>` (`<steamid2>` for a second one) |
//! | the Steam account id in `userdata\<id>` | `<accountid>` |
//! | the Steam persona | `<player>` |
//! | save and colony names | `<save>` (`<save2>`, ...) |
//!
//! A path is also found written with forward slashes, doubled backslashes (JSON), percent
//! encoding (`%5C`, `%20`, `file:///`), as `/c/Users/...` or `/mnt/c/...`, and, for a home
//! folder with a long name, by its 8.3 short name. Names (user, persona, saves) are replaced
//! only as whole words and only from 3 characters, so a short name doesn't eat other words.
//! Case is folded for any script. One pass over the text, so a replacement is never matched
//! again, and the longest rule wins at each place. Mod package IDs and Workshop ids are public
//! and stay.
//!
//! [`Redactor::restore`] takes only a [`Reply`] (what the model wrote for the player) and
//! gives a [`Shown`]: there is no way to put the real names back into a tool's arguments or
//! anything else that goes the other way.

use std::path::Path;

use serde_json::Value;

/// Names shorter than this are not replaced: they would match inside other words.
const MIN_NAME: usize = 3;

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

    /// What to hide for this window: the OS user, the game's folders, RimHub's data folder, the
    /// names of the saves read so far and the persona the loaded log names.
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
        if let Some(log) = &app.logs.loaded {
            // The persona is named near the top; the whole log isn't read for it.
            let head: String = (0..log.lines().min(3000))
                .map(|i| log.line(i))
                .collect::<Vec<_>>()
                .join("\n");
            env.persona = persona_from_log(&head);
        }
        env
    }

    pub fn path(path: Option<&Path>) -> Option<String> {
        path.map(|p| p.to_string_lossy().into_owned())
    }
}

/// The Steam persona names a Player.log states in a clearly delimited line: after
/// `persona name:` or `steam user name:`, either in quotes or as the rest of a short line.
/// Anything that looks like something else (a number, brackets, a colon, too long or short)
/// is left out: a wrong guess would hide a word that isn't a name.
pub fn persona_from_log(log: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in log.lines() {
        let lower = line.to_ascii_lowercase();
        for key in ["persona name:", "steam user name:"] {
            let Some(at) = lower.find(key) else { continue };
            let rest = line[at + key.len()..].trim();
            let name = match rest.strip_prefix('"') {
                Some(quoted) => quoted.split('"').next().unwrap_or(""),
                None => rest,
            };
            let ok = (MIN_NAME..=32).contains(&name.chars().count())
                && !name
                    .chars()
                    .all(|c| c.is_ascii_digit() || c.is_ascii_punctuation())
                && !name.contains(['[', ']', ':', '<', '>'])
                && !name.chars().any(char::is_control);
            if ok && !found.iter().any(|f| f == name) {
                found.push(name.to_owned());
            }
        }
    }
    found
}

/// What the model wrote for the player to read: the only text [`Redactor::restore`] accepts.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply(String);

impl Reply {
    pub fn new(text: impl Into<String>) -> Reply {
        Reply(text.into())
    }
}

/// A reply with the real names back in, for the screen. It is not accepted anywhere that
/// sends text out.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown(String);

impl Shown {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug)]
struct Rule {
    /// Case-folded, a character at a time.
    find: Vec<char>,
    token: String,
    /// Matches only as a whole word.
    word: bool,
}

#[derive(Debug, Default)]
pub struct Redactor {
    rules: Vec<Rule>,
    /// Token and what it stands for, for putting back.
    table: Vec<(String, String)>,
    /// Ids met so far, and the token each was given.
    seen: Vec<(String, String)>,
}

/// One character folded to lower case, in any script, keeping the character count.
fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn folded(text: &str) -> Vec<char> {
    text.chars().map(fold).collect()
}

fn percent(text: &str, keep: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) || keep.as_bytes().contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Every way a path may be written.
fn path_forms(path: &str) -> Vec<String> {
    let path = path.trim_end_matches(['/', '\\']);
    let forward = path.replace('\\', "/");
    let mut bases = vec![path.to_owned(), forward.clone(), path.replace('/', "\\")];
    // `/c/Users/..` and `/mnt/c/..` for `C:\Users\..`.
    if let [drive, b':', ..] = forward.as_bytes()
        && drive.is_ascii_alphabetic()
    {
        let rest = &forward[2..];
        let d = (*drive as char).to_ascii_lowercase();
        bases.push(format!("/{d}{rest}"));
        bases.push(format!("/mnt/{d}{rest}"));
    }
    let mut forms = Vec::new();
    for b in &bases {
        forms.push(b.clone());
        forms.push(b.replace('\\', "\\\\"));
        forms.push(percent(b, "/:"));
        forms.push(percent(b, ""));
    }
    forms.push(format!("file:///{}", percent(&forward, "/:")));
    forms.sort();
    forms.dedup();
    forms
}

/// The 8.3 short forms a long last folder name may have (`LONGNAME~1`), in `path`'s parent.
fn short_forms(path: &str) -> Vec<String> {
    let path = path.trim_end_matches(['/', '\\']);
    let Some(at) = path.rfind(['/', '\\']) else {
        return Vec::new();
    };
    let (parent, last) = (&path[..at], &path[at + 1..]);
    if last.chars().count() <= 8 && !last.contains([' ', '.']) {
        return Vec::new();
    }
    let stem: String = last
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(6)
        .collect::<String>()
        .to_ascii_uppercase();
    if stem.is_empty() {
        return Vec::new();
    }
    (1..=4)
        .map(|n| format!("{parent}{}{stem}~{n}", &path[at..at + 1]))
        .collect()
}

impl Redactor {
    pub fn new(env: &Env) -> Redactor {
        let mut r = Redactor::default();
        let mut path = |value: &Option<String>, token: &str, short: bool| {
            let Some(p) = value.as_deref().filter(|p| p.len() > 1) else {
                return;
            };
            let mut originals = vec![p.to_owned()];
            if short {
                originals.extend(short_forms(p));
            }
            for original in originals {
                for form in path_forms(&original) {
                    r.rules.push(Rule {
                        find: folded(&form),
                        token: token.into(),
                        word: false,
                    });
                }
            }
            r.table
                .push((token.into(), p.trim_end_matches(['/', '\\']).into()));
        };
        path(&env.game, "<game>", false);
        path(&env.workshop, "<workshop>", false);
        path(&env.data, "<data>", false);
        path(&env.home, "~", true);
        let mut named = |names: Vec<&String>, one: &str| {
            let mut n = 0;
            for name in names
                .into_iter()
                .filter(|n| n.trim().chars().count() >= MIN_NAME)
            {
                n += 1;
                let token = if n == 1 {
                    one.to_owned()
                } else {
                    format!("{}{n}>", one.trim_end_matches('>'))
                };
                r.rules.push(Rule {
                    find: folded(name),
                    token: token.clone(),
                    word: true,
                });
                r.table.push((token, name.clone()));
            }
        };
        named(env.user.iter().collect(), "<user>");
        named(env.persona.iter().collect(), "<player>");
        named(env.saves.iter().collect(), "<save>");
        // The longest first, so a folder inside the home folder wins over the home folder.
        r.rules
            .sort_by_key(|rule| std::cmp::Reverse(rule.find.len()));
        r
    }

    /// The token for an id, new ones numbered: `<steamid>`, `<steamid2>`, ...
    fn numbered(&mut self, base: &str, value: &str) -> String {
        if let Some((_, token)) = self
            .seen
            .iter()
            .find(|(v, t)| v == value && t.starts_with(base))
        {
            return token.clone();
        }
        let n = self
            .seen
            .iter()
            .filter(|(_, t)| t.starts_with(base))
            .count()
            + 1;
        let token = if n == 1 {
            format!("{base}>")
        } else {
            format!("{base}{n}>")
        };
        self.seen.push((value.to_owned(), token.clone()));
        self.table.push((token.clone(), value.to_owned()));
        token
    }

    /// `text` with what identifies the player replaced.
    pub fn redact(&mut self, text: &str) -> String {
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let low: Vec<char> = chars.iter().map(|&(_, c)| fold(c)).collect();
        let bytes = text.as_bytes();
        let mut out = String::with_capacity(text.len());
        let mut k = 0;
        'scan: while k < chars.len() {
            let at = chars[k].0;
            if let Some(len) = steam_id_at(bytes, at) {
                let token = self.numbered("<steamid", &text[at..at + len]);
                out.push_str(&token);
                k += len; // ASCII digits: one character a byte
                continue;
            }
            if let Some((skip, digits)) = userdata_at(text, at) {
                let token = self.numbered("<accountid", &text[at + skip..at + skip + digits]);
                out.push_str(&text[at..at + skip]);
                out.push_str(&token);
                k += skip + digits;
                continue;
            }
            for rule in &self.rules {
                let n = rule.find.len();
                if k + n > low.len() || low[k..k + n] != rule.find[..] {
                    continue;
                }
                if rule.word {
                    let before = k.checked_sub(1).map(|i| chars[i].1);
                    let after = chars.get(k + n).map(|&(_, c)| c);
                    if before.is_some_and(char::is_alphanumeric)
                        || after.is_some_and(char::is_alphanumeric)
                    {
                        continue;
                    }
                }
                out.push_str(&rule.token);
                k += n;
                continue 'scan;
            }
            out.push(chars[k].1);
            k += 1;
        }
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

    /// A reply with the tokens turned back into what they stand for, for showing the player.
    /// A `~` is only a token at the start of a path.
    pub fn restore(&self, reply: &Reply) -> Shown {
        let text = reply.0.as_str();
        let mut tokens: Vec<&(String, String)> = self.table.iter().collect();
        tokens.sort_by_key(|(t, _)| std::cmp::Reverse(t.len()));
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        'scan: while i < text.len() {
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
        Shown(out)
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

/// `userdata\<account id>` at `at`: how many bytes come before the digits, and how many digits.
fn userdata_at(text: &str, at: usize) -> Option<(usize, usize)> {
    const KEY: &str = "userdata";
    let head = text.get(at..at + KEY.len() + 1)?;
    if !head.as_bytes()[..KEY.len()].eq_ignore_ascii_case(KEY.as_bytes())
        || !head.ends_with(['/', '\\'])
    {
        return None;
    }
    if text[..at]
        .chars()
        .next_back()
        .is_some_and(char::is_alphanumeric)
    {
        return None;
    }
    let digits = text[at + head.len()..]
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    (digits >= 5).then_some((head.len(), digits))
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

    fn restored(r: &Redactor, text: &str) -> String {
        r.restore(&Reply::new(text)).as_str().to_owned()
    }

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
        assert_eq!(r.redact(&value.to_string()), red.to_string());
    }

    #[test]
    fn other_ways_of_writing_a_path_are_found_too() {
        let mut r = Redactor::new(&Env {
            home: Some(r"C:\Users\Madeup Longname".into()),
            user: Some("Madeup Longname".into()),
            ..Env::default()
        });
        for written in [
            "C:/Users/Madeup Longname/x",
            "C:/Users/Madeup%20Longname/x",
            "C%3A%5CUsers%5CMadeup%20Longname%5Cx",
            "file:///C:/Users/Madeup%20Longname/x",
            "/c/Users/Madeup Longname/x",
            "/mnt/c/Users/Madeup Longname/x",
            r"C:\Users\MADEUP~1\x",
            r"c:\users\madeup~2\x",
        ] {
            let red = r.redact(written);
            assert!(
                !red.to_lowercase().contains("madeup") && red.starts_with('~'),
                "{written} -> {red}"
            );
        }
        // Steam's account id in userdata, in either slash.
        let mut s = Redactor::new(&Env::default());
        assert_eq!(
            s.redact(r"C:\Steam\userdata\123456789\config and /steam/userdata/123456789/x and userdata\987654321"),
            r"C:\Steam\userdata\<accountid>\config and /steam/userdata/<accountid>/x and userdata\<accountid2>"
        );
        assert_eq!(
            s.redact("userdata\\12"),
            "userdata\\12",
            "too short to be an id"
        );
    }

    #[test]
    fn names_match_whole_words_from_three_characters_in_any_script() {
        let mut r = Redactor::new(&Env {
            user: Some("Zoë".into()),
            persona: vec!["Al".into(), "Иван".into()],
            saves: vec!["Rim".into(), "ab".into()],
            ..Env::default()
        });
        assert_eq!(
            r.redact("Zoë, ZOË and Zoëy; Al and ab stay"),
            "<user>, <user> and Zoëy; Al and ab stay"
        );
        // The second persona is the first long enough, so it is `<player>`.
        assert_eq!(r.redact("привет, ИВАН! Иванов"), "привет, <player>! Иванов");
        assert_eq!(
            r.redact("Rim, Rimworld, a Rim."),
            "<save>, Rimworld, a <save>."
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
        assert_eq!(restored(&r, &red), text);
        // A tilde that isn't a path start stays a tilde.
        assert_eq!(
            restored(&r, "about ~5 mods, ~\\x"),
            "about ~5 mods, C:\\Users\\madeup_user\\x"
        );
        assert_eq!(r.redact("Größe — 名前 madeup_user"), "Größe — 名前 <user>");
    }

    #[test]
    fn the_persona_is_taken_only_from_clearly_delimited_lines() {
        let log = "[Steam] Steam persona name: MadeUpPersona\nsteam user name: \"Other One\" extra\n\
                   persona name: 12345\npersona name: [x]\npersona name: ab\nlogged in as Nobody\nthe persona name: is unknown: really";
        assert_eq!(persona_from_log(log), vec!["MadeUpPersona", "Other One"]);
    }

    #[test]
    fn tool_results_are_always_redacted_and_arguments_are_never_restored() {
        use crate::assistant::tools::result_for_model;
        let mut r = Redactor::new(&env());
        let out = result_for_model(
            &mut r,
            Ok(json!({ "file": r"C:\Users\madeup_user\Mods\a.xml", "by": "MadeUpPersona" })),
        );
        assert_eq!(out, json!({ "file": r"~\Mods\a.xml", "by": "<player>" }));
        let err = result_for_model(&mut r, Err(format!("No such file: {ID}")));
        assert_eq!(err, json!({ "error": "No such file: <steamid>" }));

        // The only way back is `restore(&Reply)`, which returns a `Shown`; no function that sends
        // text out takes one. A token the model writes into a tool's arguments stays a token:
        // the tool looks for a file named `<game>`, not for the game folder.
        let mut app = crate::app::App::demo();
        let said = crate::assistant::tools::call_now(
            &mut app,
            "read_mod_file",
            &json!({ "id": "x", "path": "<game>/Mods/a.xml" }),
        );
        assert!(said.is_err());
        let uid = app.mods.list(crate::model::Side::Active)[0];
        let name = app.mods.get(uid).unwrap().name.clone();
        let said = crate::assistant::tools::call_now(
            &mut app,
            "read_mod_file",
            &json!({ "id": name, "path": "~/x.xml" }),
        );
        assert!(said.is_err(), "`~` is not a folder to a tool");
    }
}
