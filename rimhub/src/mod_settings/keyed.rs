//! Readable labels and tooltips for a mod's settings, from the mod's own `Languages/<lang>/Keyed`
//! files. Many mods key their settings screen's text by the field name (`MyMod_maxRaid`,
//! `MyMod_maxRaid_Tooltip`), so a best-effort match per field shows the author's own wording.
//!
//! Reading touches the disk, so the open file's mod is read on a thread (`sync`, landed by
//! `poll`) and kept per mod folder and language. Made-up mods get made-up text from here, and
//! nothing is read for them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use rimstack_core::rimworld::loadfolders;

use crate::app::App;

/// A Keyed file over this is skipped.
const MOST_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Keyed files read for one mod and language.
const MOST_FILES: usize = 200;
/// A label longer than this is a sentence, not a name.
const MOST_LABEL: usize = 200;
const MOST_TIP: usize = 600;
const TIP_ENDS: [&str; 6] = [
    "_tooltip",
    "tooltip",
    "_desc",
    "desc",
    "_description",
    "description",
];

/// What the mod says about one setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub label: String,
    pub tip: Option<String>,
}

/// A mod's Keyed text in one language, over its English.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Labels {
    /// Lower-cased key to its text, markup not yet stripped.
    keys: HashMap<String, String>,
}

impl Labels {
    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// The label and tooltip for a field, if some key looks like it.
    pub fn find(&self, field: &str) -> Option<Found> {
        let f = field.to_lowercase();
        if f.is_empty() {
            return None;
        }
        let bare = f.chars().count() >= 4;
        let (key, label) = self
            .keys
            .iter()
            .filter(|(k, _)| {
                **k == f
                    || k.ends_with(&format!("_{f}"))
                    || k.ends_with(&format!(".{f}"))
                    || (bare && k.ends_with(&f))
            })
            .filter_map(|(k, v)| {
                let said = clean(v);
                (!said.is_empty() && said.chars().count() <= MOST_LABEL).then_some((k, said))
            })
            // The shortest key, then the first alphabetically, so a pick never depends on the map.
            .min_by(|a, b| (a.0.len(), a.0).cmp(&(b.0.len(), b.0)))?;
        let tip = TIP_ENDS
            .iter()
            .filter_map(|end| self.keys.get(&format!("{key}{end}")))
            .map(|v| clean(v))
            .find(|t| !t.is_empty())
            .map(|t| match t.chars().count() > MOST_TIP {
                true => t.chars().take(MOST_TIP).collect::<String>() + "…",
                false => t,
            });
        Some(Found { label, tip })
    }
}

/// The text without the game's markup (`<color=#fff>`, `</b>`, `{0}`), on one line.
pub fn clean(text: &str) -> String {
    let text = text.replace("\\n", " ");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find(['<', '{']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let (open, close) = match tail.starts_with('<') {
            true => ('<', '>'),
            false => ('{', '}'),
        };
        let skip = tail.find(close).filter(|end| *end <= 40).filter(|end| {
            let inner = tail[1..*end].trim_start_matches('/');
            match open {
                '<' => inner.starts_with(|c: char| c.is_ascii_alphabetic() || c == '#'),
                _ => inner.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
            }
        });
        match skip {
            Some(end) => rest = &tail[end + 1..],
            None => {
                out.push(open);
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The RimWorld language folders for a RimHub language, most wanted first.
fn folder_names(locale: &str) -> &'static [&'static str] {
    match locale {
        "de" => &["German"],
        "es" => &["Spanish", "SpanishLatin"],
        "fr" => &["French"],
        "it" => &["Italian"],
        "pl" => &["Polish"],
        "pt" => &["Portuguese", "PortugueseBrazilian"],
        "ru" => &["Russian"],
        "ko" => &["Korean"],
        "zh" => &["ChineseSimplified", "ChineseTraditional"],
        _ => &["English"],
    }
}

/// Whether a `Languages` subfolder is the language `name`: the same, or with a suffix such as
/// `German (Deutsch)`.
fn is_language(folder: &str, name: &str) -> bool {
    let folder = folder.to_lowercase();
    let name = name.to_lowercase();
    folder == name
        || folder
            .strip_prefix(&name)
            .is_some_and(|rest| rest.starts_with([' ', '(', '_', '-']))
}

/// Keyed text read: English, and the player's language, kept apart so the second can lay over
/// the first.
#[derive(Default)]
struct Texts {
    english: Vec<String>,
    wanted: Vec<String>,
}

impl Texts {
    fn build(self) -> Labels {
        let mut keys = HashMap::new();
        for xml in self.english.iter().chain(&self.wanted) {
            let Ok(doc) = roxmltree::Document::parse(xml) else {
                continue;
            };
            for e in doc.root_element().children().filter(|n| n.is_element()) {
                let text: String = e
                    .descendants()
                    .filter(|n| n.is_text())
                    .filter_map(|n| n.text())
                    .collect();
                let text = text.trim();
                if !text.is_empty() {
                    keys.insert(e.tag_name().name().to_lowercase(), text.to_owned());
                }
            }
        }
        Labels { keys }
    }
}

/// Every `.xml` under `dir`, a few levels down.
fn xml_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = read.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() && depth > 0 {
            xml_files(&path, depth - 1, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("xml"))
        {
            out.push(path);
        }
    }
}

/// Reads a mod's Keyed files from its folder and its load folders.
pub fn read_mod(root: &Path, game_version: &str, locale: &str) -> Labels {
    let wanted = folder_names(locale);
    let mut texts = Texts::default();
    let mut files = 0;
    for dir in loadfolders::every_folder(root, game_version) {
        let Ok(langs) = std::fs::read_dir(dir.join("Languages")) else {
            continue;
        };
        let mut langs: Vec<_> = langs.flatten().filter(|e| e.path().is_dir()).collect();
        langs.sort_by_key(|e| e.file_name());
        for lang in langs {
            let name = lang.file_name().to_string_lossy().into_owned();
            let is_english = is_language(&name, "English");
            let is_wanted = wanted.iter().any(|w| is_language(&name, w));
            if !is_english && !is_wanted {
                continue;
            }
            let mut found = Vec::new();
            xml_files(&lang.path().join("Keyed"), 3, &mut found);
            for path in found {
                if files >= MOST_FILES {
                    return texts.build();
                }
                files += 1;
                let small = std::fs::metadata(&path).is_ok_and(|m| m.len() <= MOST_FILE_BYTES);
                let Some(text) = small.then(|| std::fs::read(&path).ok()).flatten() else {
                    continue;
                };
                let text = String::from_utf8_lossy(&text)
                    .trim_start_matches('\u{feff}')
                    .to_owned();
                // The player's language lays over English; with English chosen, it is both.
                match is_wanted {
                    true => texts.wanted.push(text),
                    false => texts.english.push(text),
                }
            }
        }
    }
    texts.build()
}

/// Made-up Keyed text for a made-up mod: English, German, and one setting left unlabelled.
fn made_up(folder: &str, locale: &str) -> Labels {
    let english = format!(
        "<LanguageData>\n<{folder}_steelCostFactor>Steel cost factor</{folder}_steelCostFactor>\n<{folder}_steelCostFactor_Tooltip>How much steel a building costs, as a multiple of the usual. &lt;color=#aaaaaa&gt;Applies to new orders.&lt;/color&gt;</{folder}_steelCostFactor_Tooltip>\n<{folder}_showLetters>Show letters</{folder}_showLetters>\n<{folder}_showLetters_Tooltip>Say it with a letter when something happens, not just a message.</{folder}_showLetters_Tooltip>\n</LanguageData>"
    );
    let german = format!(
        "<LanguageData>\n<{folder}_showLetters>Briefe zeigen</{folder}_showLetters>\n</LanguageData>"
    );
    let mut texts = Texts {
        english: vec![english],
        wanted: Vec::new(),
    };
    if locale == "de" {
        texts.wanted.push(german);
    }
    texts.build()
}

/// Where a file's mod keeps its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Origin {
    Folder(PathBuf, String),
    MadeUp(String),
}

impl Origin {
    pub(super) fn key(&self) -> String {
        match self {
            Origin::Folder(dir, _) => dir.display().to_string(),
            Origin::MadeUp(name) => format!("made-up:{name}"),
        }
    }

    fn read(&self, locale: &str) -> Labels {
        match self {
            Origin::Folder(dir, version) => read_mod(dir, version, locale),
            Origin::MadeUp(folder) => made_up(folder, locale),
        }
    }
}

pub(super) fn origin(app: &App, file: &str) -> Option<Origin> {
    let at = app
        .mod_settings
        .files()
        .iter()
        .position(|f| f.name == file)?;
    let uid = super::listed(app).all.get(at)?.uid?;
    let m = app.mods.get(uid)?;
    let library = app.game.as_ref().map(|g| &g.library);
    match m.installed.and_then(|id| library?.get(id)) {
        Some(i) if !i.leftover => Some(Origin::Folder(
            i.path.clone(),
            library?.game_version.clone(),
        )),
        Some(_) => None,
        None if m.id.is_empty() && m.installed.is_none() => {
            Some(Origin::MadeUp(super::made_up_folder(&m.name)))
        }
        None => None,
    }
}

type Key = (String, String);

/// The labels of the file on show, and what's being read.
#[derive(Default)]
pub struct Slot {
    cache: HashMap<Key, Arc<Labels>>,
    /// The file, the key it was read for, and what was read.
    current: Option<(String, Key, Arc<Labels>)>,
    loading: Option<(String, Key, Receiver<Arc<Labels>>)>,
    /// Bumped when the labels change, so rows are drawn again.
    pub rev: u64,
    matched: std::cell::RefCell<Option<(String, u64, bool)>>,
}

impl Slot {
    /// What the mod says about a field of the file on show.
    pub fn of(&self, file: &str, field: &str) -> Option<Found> {
        let (name, _, labels) = self.current.as_ref()?;
        (name == file).then(|| labels.find(field))?
    }

    /// Whether any field's label was found: for the editor's note and its taller rows.
    pub fn any(&self, file: &str, fields: impl IntoIterator<Item = impl AsRef<str>>) -> bool {
        if let Some((f, rev, any)) = &*self.matched.borrow()
            && f == file
            && *rev == self.rev
        {
            return *any;
        }
        let any = fields
            .into_iter()
            .any(|f| self.of(file, f.as_ref()).is_some());
        *self.matched.borrow_mut() = Some((file.to_owned(), self.rev, any));
        any
    }

    fn set(&mut self, file: String, key: Key, labels: Arc<Labels>) {
        self.cache.insert(key.clone(), labels.clone());
        self.current = Some((file, key, labels));
        self.rev += 1;
    }
}

/// Starts reading the Keyed text of the file on show, if it isn't read; true when it changed.
pub fn sync(app: &mut App) -> bool {
    let Some(file) = app.mod_settings.view.as_ref().map(|v| v.file.clone()) else {
        return false;
    };
    let Some(origin) = origin(app, &file) else {
        let had = app.mod_settings.labels.current.take().is_some();
        app.mod_settings.labels.loading = None;
        app.mod_settings.labels.rev += had as u64;
        return had;
    };
    let locale = crate::language::current_locale().to_owned();
    let key: Key = (origin.key(), locale.clone());
    let slot = &mut app.mod_settings.labels;
    let same = |k: &Key, f: &str| *k == key && f == file;
    if slot.current.as_ref().is_some_and(|(f, k, _)| same(k, f))
        || slot.loading.as_ref().is_some_and(|(f, k, _)| same(k, f))
    {
        return false;
    }
    if let Some(labels) = slot.cache.get(&key).cloned() {
        slot.loading = None;
        slot.set(file, key, labels);
        return true;
    }
    let read = move || Arc::new(origin.read(&locale));
    match app.waker.clone() {
        Some(wake) => {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(read());
                wake();
            });
            app.mod_settings.labels.loading = Some((file, key, rx));
            false
        }
        None => {
            app.mod_settings.labels.set(file, key, read());
            true
        }
    }
}

/// Lands finished reading; true when the labels changed.
pub fn poll(app: &mut App) -> bool {
    let slot = &mut app.mod_settings.labels;
    let Some((_, _, rx)) = &slot.loading else {
        return false;
    };
    let Ok(labels) = rx.try_recv() else {
        return false;
    };
    let (file, key, _) = slot.loading.take().expect("just seen");
    slot.set(file, key, labels);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, at: &str, text: &str) {
        let path = root.join(at);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn data(pairs: &[(&str, &str)]) -> String {
        let body: String = pairs
            .iter()
            .map(|(k, v)| format!("<{k}>{v}</{k}>"))
            .collect();
        format!("<LanguageData>{body}</LanguageData>")
    }

    fn labels(pairs: &[(&str, &str)]) -> Labels {
        Texts {
            english: vec![data(pairs)],
            wanted: Vec::new(),
        }
        .build()
    }

    #[test]
    fn several_prefixes_match_a_field_case_blind() {
        let l = labels(&[
            ("MyMod_maxRaid", "Largest raid"),
            ("OtherMod.minSpeed", "Slowest pace"),
            ("ThirdModDropRate", "Drop rate"),
            ("Fourth_Settings_colonyName", "Colony name"),
            ("plain", "Plain one"),
        ]);
        let label = |f: &str| l.find(f).map(|x| x.label);
        assert_eq!(label("maxRaid").as_deref(), Some("Largest raid"));
        assert_eq!(label("MAXRAID").as_deref(), Some("Largest raid"));
        assert_eq!(label("minSpeed").as_deref(), Some("Slowest pace"));
        assert_eq!(label("dropRate").as_deref(), Some("Drop rate"));
        assert_eq!(label("colonyName").as_deref(), Some("Colony name"));
        assert_eq!(label("plain").as_deref(), Some("Plain one"));
        assert_eq!(label("missing"), None);
        // A short field only matches whole or after a separator.
        let short = labels(&[("MyModOn", "Wrong"), ("MyMod_on", "Right")]);
        assert_eq!(short.find("on").unwrap().label, "Right");
        assert_eq!(labels(&[("MyModOn", "Wrong")]).find("on"), None);
    }

    #[test]
    fn the_shortest_key_wins_and_bad_labels_are_skipped() {
        let long = "x".repeat(201);
        let l = labels(&[
            ("A_B_C_size", "Long key"),
            ("A_size", "Short key"),
            ("B_depth", ""),
            ("C_depth", &long),
            ("D_depth", "Depth"),
        ]);
        assert_eq!(l.find("size").unwrap().label, "Short key");
        assert_eq!(l.find("depth").unwrap().label, "Depth");
    }

    #[test]
    fn tooltips_come_from_the_same_key_and_markup_goes() {
        let l = labels(&[
            ("M_a", "&lt;b&gt;Alpha&lt;/b&gt; {0}"),
            (
                "M_a_Tooltip",
                "Hot &lt;color=#ff0000&gt;red&lt;/color&gt; and {1} cold",
            ),
            ("M_b", "Beta"),
            ("M_bDesc", "Beta says"),
            ("M_c", "Gamma"),
            ("M_c_Description", "Gamma says\\nover two lines"),
            ("M_d", "Delta"),
        ]);
        assert_eq!(
            l.find("a"),
            Some(Found {
                label: "Alpha".into(),
                tip: Some("Hot red and cold".into())
            })
        );
        assert_eq!(l.find("b").unwrap().tip.as_deref(), Some("Beta says"));
        assert_eq!(
            l.find("c").unwrap().tip.as_deref(),
            Some("Gamma says over two lines")
        );
        assert_eq!(l.find("d").unwrap().tip, None);
        assert_eq!(clean("a < b and {not closed"), "a < b and {not closed");
    }

    #[test]
    fn language_folders_may_carry_suffixes() {
        assert!(is_language("German (Deutsch)", "German"));
        assert!(is_language("german", "German"));
        assert!(!is_language("Germanic", "German"));
        assert!(is_language("ChineseSimplified", "ChineseSimplified"));
        assert!(!is_language("PortugueseBrazilian", "Portuguese"));
    }

    #[test]
    fn a_mods_keyed_files_are_read_from_its_load_folders_in_two_languages() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(
            r,
            "Languages/English/Keyed/Main.xml",
            &data(&[("Mod_one", "One"), ("Mod_two", "Two")]),
        );
        write(
            r,
            "Languages/German (Deutsch)/Keyed/Main.xml",
            &data(&[("Mod_one", "Eins")]),
        );
        write(
            r,
            "Languages/French/Keyed/Main.xml",
            &data(&[("Mod_one", "Un"), ("Mod_three", "Trois")]),
        );
        write(
            r,
            "1.5/Languages/English/Keyed/Sub/More.xml",
            &data(&[("Mod_three", "Three")]),
        );
        write(
            r,
            "Common/Languages/English/Keyed/Common.xml",
            &data(&[("Mod_four", "Four")]),
        );
        // A different version folder, left out.
        write(
            r,
            "1.0/Languages/English/Keyed/Old.xml",
            &data(&[("Mod_five", "Five")]),
        );
        // A bad file and an oversized one are skipped.
        write(r, "Languages/English/Keyed/Bad.xml", "<LanguageData><oops");
        write(
            r,
            "Languages/English/Keyed/Huge.xml",
            &data(&[("Mod_huge", &"y".repeat(2 * 1024 * 1024 + 10))]),
        );

        let de = read_mod(r, "1.5", "de");
        let word = |l: &Labels, f: &str| l.find(f).map(|x| x.label);
        assert_eq!(word(&de, "one").as_deref(), Some("Eins"));
        // Not in German: English fills in.
        assert_eq!(word(&de, "two").as_deref(), Some("Two"));
        assert_eq!(word(&de, "three").as_deref(), Some("Three"));
        assert_eq!(word(&de, "four").as_deref(), Some("Four"));
        assert_eq!(word(&de, "five"), None);
        assert_eq!(word(&de, "huge"), None);

        // French isn't a language RimHub has: English it is.
        let en = read_mod(r, "1.5", "en");
        assert_eq!(word(&en, "one").as_deref(), Some("One"));
        let ru = read_mod(r, "1.5", "ru");
        assert_eq!(word(&ru, "one").as_deref(), Some("One"));
        assert!(read_mod(&r.join("nothing"), "1.5", "en").is_empty());
    }

    #[test]
    fn at_most_two_hundred_files_are_read() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..210 {
            write(
                dir.path(),
                &format!("Languages/English/Keyed/f{n:03}.xml"),
                &data(&[(&format!("M_k{n:03}"), "v")]),
            );
        }
        let l = read_mod(dir.path(), "1.5", "en");
        assert_eq!(l.keys.len(), MOST_FILES);
    }
}
