//! The language RimHub speaks: RimStack's nine translations (`crates/app/assets/languages`),
//! with RimHub's own wordings (`rimhub/languages`) laid over them for texts RimStack doesn't
//! have. A text either table lacks is shown in its English.
//!
//! The UI looks texts up while it builds a frame: `ui::view` installs the chosen language for
//! the thread, then `tr("Settings")` gives a plain text and `tr!("{} of {}", a, b)` /
//! `tr_n!(n, "{} mod", "{} mods")` fill RimStack's `{}` places and pick a plural form the
//! way the language counts (core's `Sentence`). Keys, roles and actions never go through here:
//! only what a player reads.

use std::cell::Cell;
use std::sync::LazyLock;

use rimstack_core::base::sentence::{self, Sentence};
use rimstack_core::base::translate::{self, Counting};
use serde_json::{Map, Value};

pub struct Language {
    /// The tag kept in `settings.json`, and matched against the system's languages.
    pub locale: &'static str,
    /// The language's own name for itself, as the picker shows it.
    pub name: &'static str,
    words: LazyLock<Words>,
}

struct Words {
    table: Map<String, Value>,
    counting: Counting,
}

impl Words {
    /// RimStack's table with RimHub's laid over it. `translate::table` drops an own wording
    /// that doesn't keep its English's `{}` places, so a slip in RimHub's file can't break a
    /// sentence; RimStack's wording (or the English) stands instead.
    fn of(shipped: &str, own: &str) -> Words {
        let table = translate::table(shipped, own);
        let locale = table.get(translate::LOCALE).and_then(Value::as_str);
        let counting = Counting::of(locale.unwrap_or("en"));
        Words { table, counting }
    }
}

macro_rules! language {
    ($locale:literal, $name:literal) => {
        Language {
            locale: $locale,
            name: $name,
            words: LazyLock::new(|| {
                Words::of(
                    include_str!(concat!(
                        "../../crates/app/assets/languages/",
                        $name,
                        ".json"
                    )),
                    include_str!(concat!("../languages/", $name, ".json")),
                )
            }),
        }
    };
}

/// English first: it's the fallback, and the default before the player picks.
pub static LANGUAGES: [Language; 9] = [
    Language {
        locale: "en",
        name: "English",
        words: LazyLock::new(|| Words::of("{}", "{}")),
    },
    language!("de", "Deutsch"),
    language!("es", "Español"),
    language!("fr", "Français"),
    language!("it", "Italiano"),
    language!("pl", "Polski"),
    language!("pt", "Português"),
    language!("ru", "Русский"),
    language!("ko", "한국어"),
];

pub fn find(locale: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|language| language.locale == locale)
}

/// The language a saved choice names; English when there's none, or it's one RimHub no
/// longer has.
pub fn effective(locale: Option<&str>) -> &'static Language {
    locale.and_then(find).unwrap_or(&LANGUAGES[0])
}

/// The system's language when RimHub has it, for a player who hasn't chosen yet.
pub fn system() -> &'static str {
    let preferred: Vec<_> = sys_locale::get_locales().collect();
    let offered = LANGUAGES
        .each_ref()
        .map(|language| (language.locale, language.locale));
    translate::detected(&preferred, &offered).unwrap_or("en")
}

thread_local! {
    // Set by `ui::view` at the top of every frame, so virtual rows and helpers built during
    // the frame (which aren't handed the App) speak the same language.
    static ON_SCREEN: Cell<&'static Language> = const { Cell::new(&LANGUAGES[0]) };
}

pub fn install(locale: Option<&str>) {
    ON_SCREEN.set(effective(locale));
}

/// The current language, for capturing when work is sent to another thread.
pub fn current_locale() -> &'static str {
    ON_SCREEN.get().locale
}

/// The text in the language on screen, or its English.
pub fn tr(english: &str) -> &str {
    ON_SCREEN.get().word(english)
}

/// A core sentence (a filled `{}` text, a count) in the language on screen.
pub fn put(said: &Sentence) -> String {
    said.put(ON_SCREEN.get())
}

/// A heading shown in capitals, in the language on screen ("DETAILS", "DÉTAILS").
pub fn upper(english: &str) -> String {
    tr(english).to_uppercase()
}

/// `tr!("{} of {}", a, b)`: a text with places, looked up then filled.
#[macro_export]
macro_rules! tr {
    ($($all:tt)*) => { $crate::language::put(&rimstack_core::say!($($all)*)) };
}

/// `tr_n!(n, "{} mod", "{} mods")`: a count, in the form the language uses for `n`.
#[macro_export]
macro_rules! tr_n {
    ($($all:tt)*) => { $crate::language::put(&rimstack_core::say_n!($($all)*)) };
}

/// `tr_count!(n, "{} needs {} mod", "{} needs {} mods", name, n)`: a count that isn't the
/// first place. The form is picked for `n`; the parts fill the places in order.
#[macro_export]
macro_rules! tr_count {
    ($n:expr, $one:literal, $many:literal $(, $part:expr)* $(,)?) => {
        $crate::language::fill(
            &$crate::language::form($n, $one, $many),
            &[$(&$part),*],
        )
    };
}

/// The form of a counted text the language on screen uses for `n`, places still open.
pub fn form(n: usize, one: &str, many: &str) -> String {
    let language = ON_SCREEN.get();
    let (one, many) = (language.word(one), language.word(many));
    language.words.counting.pick(n, one, many).to_owned()
}

/// Fills a text's `{}` places in order, as core's sentences do.
pub fn fill(form: &str, parts: &[&dyn std::fmt::Display]) -> String {
    let mut pieces = form.split("{}");
    let mut out = pieces.next().unwrap_or_default().to_owned();
    for (piece, part) in pieces.zip(parts) {
        out.push_str(&part.to_string());
        out.push_str(piece);
    }
    out
}

impl Language {
    pub fn word<'a>(&'a self, english: &'a str) -> &'a str {
        if self.locale == "en" {
            return english;
        }
        self.words
            .table
            .get(english)
            .and_then(Value::as_str)
            .filter(|word| !word.is_empty())
            .unwrap_or(english)
    }
}

impl sentence::Language for Language {
    fn word<'a>(&'a self, english: &'a str) -> &'a str {
        Language::word(self, english)
    }

    fn counting(&self) -> &Counting {
        &self.words.counting
    }

    fn number(&self, n: i64) -> String {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proc_macro2::{Delimiter, TokenStream, TokenTree};
    use std::collections::BTreeSet;
    use std::path::Path;

    fn literal_keys(tokens: TokenStream, keys: &mut BTreeSet<String>) {
        let tokens: Vec<_> = tokens.into_iter().collect();
        for (index, token) in tokens.iter().enumerate() {
            if let TokenTree::Group(group) = token {
                literal_keys(group.stream(), keys);
                continue;
            }
            let TokenTree::Ident(name) = token else {
                continue;
            };
            let positions: &[usize] = match name.to_string().as_str() {
                "tr" | "upper" | "named" | "say" => &[0],
                "tr_n" | "tr_count" | "form" | "say_n" => &[1, 2],
                _ => continue,
            };
            let mut next = tokens[index + 1..].iter();
            let group = match next.next() {
                Some(TokenTree::Punct(punct)) if punct.as_char() == '!' => next.next(),
                other => other,
            };
            let Some(TokenTree::Group(group)) = group else {
                continue;
            };
            if group.delimiter() != Delimiter::Parenthesis {
                continue;
            }
            let args = group.stream().into_iter().collect::<Vec<_>>();
            let args =
                args.split(|token| matches!(token, TokenTree::Punct(p) if p.as_char() == ','));
            for (at, arg) in args.enumerate().take(3) {
                if positions.contains(&at)
                    && let [TokenTree::Literal(literal)] = arg
                    && let Ok(string) = syn::parse_str::<syn::LitStr>(&literal.to_string())
                {
                    keys.insert(string.value());
                }
            }
        }
    }

    fn source_keys(folder: &Path, keys: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                source_keys(&path, keys);
            } else if path.extension().is_some_and(|ext| ext == "rs")
                && !path
                    .file_stem()
                    .unwrap()
                    .to_string_lossy()
                    .ends_with("tests")
            {
                let source = std::fs::read_to_string(&path)
                    .unwrap()
                    .replace("\r\n", "\n");
                let production = source.split("#[cfg(test)]\nmod tests {").next().unwrap();
                let tokens = production
                    .parse()
                    .unwrap_or_else(|e| panic!("{path:?}: {e}"));
                literal_keys(tokens, keys);
            }
        }
    }

    #[test]
    fn reports_literal_translation_coverage() {
        let mut keys = BTreeSet::new();
        source_keys(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut keys,
        );
        literal_keys(
            include_str!("../../crates/core/src/base/elapsed.rs")
                .split("#[cfg(test)]")
                .next()
                .unwrap()
                .parse()
                .unwrap(),
            &mut keys,
        );
        assert!(keys.contains("No changes"));
        assert!(keys.contains("{} mods"));
        for language in LANGUAGES.iter().skip(1) {
            let covered = keys
                .iter()
                .filter(|key| {
                    language
                        .words
                        .table
                        .get(*key)
                        .and_then(Value::as_str)
                        .is_some_and(|wording| !wording.is_empty())
                })
                .count();
            assert!(covered > 0, "{} has no translations", language.name);
            println!(
                "{}: {covered}/{} ({:.1}%)",
                language.name,
                keys.len(),
                100.0 * covered as f64 / keys.len() as f64
            );
        }
    }

    #[test]
    fn shipped_catalogs_match_their_locale_and_fall_back_to_english() {
        for language in LANGUAGES.iter().skip(1) {
            assert_eq!(
                language.words.table[translate::LOCALE],
                language.locale,
                "{}",
                language.name
            );
            install(Some(language.locale));
            assert_eq!(
                tr("This sentence exists only in RimHub."),
                "This sentence exists only in RimHub."
            );
        }
        install(Some("fr"));
        assert_eq!(tr("Settings"), "Réglages");
        install(Some("unsupported"));
        assert_eq!(tr("Settings"), "Settings");
    }

    #[test]
    fn own_wordings_fit_their_english_and_name_their_locale() {
        // Every RimHub wording must keep its English's places and edges, or `translate::table`
        // quietly drops it; this catches the slip when the file is edited.
        let own = |name: &str| -> Map<String, Value> {
            let path = format!("{}/languages/{name}.json", env!("CARGO_MANIFEST_DIR"));
            let text = std::fs::read_to_string(&path).unwrap();
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
        };
        for language in LANGUAGES.iter().skip(1) {
            let words = own(language.name);
            assert_eq!(
                words[translate::LOCALE],
                language.locale,
                "{}",
                language.name
            );
            let forms = language.words.counting.plural_forms();
            for (english, said) in &words {
                if english == translate::LOCALE {
                    continue;
                }
                let said = said.as_str().unwrap();
                assert_eq!(
                    translate::misfit(english, said, forms),
                    None,
                    "{}: {english:?} as {said:?}",
                    language.name
                );
                assert_eq!(language.word(english), said, "{}", language.name);
            }
        }
    }

    #[test]
    fn sentences_fill_places_and_count_as_the_language_does() {
        install(Some("pl"));
        assert_eq!(tr_n!(1, "{} mod", "{} mods"), "1 mod");
        assert_eq!(tr_n!(3, "{} mod", "{} mods"), "3 mody");
        assert_eq!(tr_n!(5, "{} mod", "{} mods"), "5 modów");
        install(Some("ru"));
        let ago = rimstack_core::base::elapsed::ago;
        assert_eq!(put(&ago(3 * 60)), "3 минуты назад");
        assert_eq!(put(&ago(5 * 60)), "5 минут назад");
        install(Some("de"));
        assert_eq!(upper("Details"), "DETAILS");
        assert_eq!(tr!("List: {}", "Medieval"), "Liste: Medieval");
        install(None);
        assert_eq!(tr!("List: {}", "Medieval"), "List: Medieval");
        assert_eq!(tr_n!(2, "{} mod", "{} mods"), "2 mods");
        assert_eq!(
            tr_count!(1, "{} needs {} mod", "{} needs {} mods", "Core", 1),
            "Core needs 1 mod"
        );
        assert_eq!(
            tr_count!(4, "{} needs {} mod", "{} needs {} mods", "Core", 4),
            "Core needs 4 mods"
        );
    }
}
