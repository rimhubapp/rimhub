//! The Mods filter's words, as RimStack's filter reads them (`mods::list::filter` and its
//! offers): plain words look in a mod's name, author, package ID, category and tags; a word like
//! `is:new` or `author:ann` asks about one thing; a `!` in front leaves out what it would keep.
//!
//! One table, `WORDS`, is what the filter understands without a value and what the Inactive
//! panel's filter menu offers, so the two can't drift apart. Words with a value (`author:`,
//! `tag:`, `version:`, `older:`, `patches:`, `in:list:`) are in `VALUED`.
//!
//! Most words are answered from the mod itself. A few need the rest of the app (whether a mod is
//! new, has your note, needs a mod that isn't installed, or is in a kept list): the app works
//! those out (`crate::inactive::sync`) and hands them to `Mods` as marked sets, keyed by the
//! word.

use std::collections::{HashMap, HashSet};

use rimstack_core::base::translate::named;
use rimstack_core::mods::list::Mod;

use crate::app::App;
use crate::model::{IN_SEARCH, Mods, Side, rule_key};

/// A word the filter takes on its own, with what the menu calls it and what it keeps.
pub struct Word {
    pub word: &'static str,
    pub label: &'static str,
    pub about: &'static str,
}

const fn word(word: &'static str, label: &'static str, about: &'static str) -> Word {
    Word { word, label, about }
}

pub const NEW: &str = "is:new";
pub const NOTE: &str = "has:note";
pub const MISSING_DEPS: &str = "is:missing-deps";
pub const ERRORS: &str = "is:error";
pub const WARNINGS: &str = "is:warning";
pub const CONFLICT: &str = "is:conflict";
pub const REPLACED: &str = "is:replaced";
pub const UPDATED: &str = "is:updated";
/// Players consider it working on this game version (a figure of 70% or more).
pub const PLAYERS_OK: &str = "is:players-ok";
/// `in:list:<name>`: in that kept list, its name written with `-` for spaces, any case.
pub const IN_LIST: &str = "in:list:";

/// What the filter menu offers, in its order. Every one is a word `Filter::parse` knows.
pub const WORDS: &[Word] = &[
    word(
        NEW,
        named("New"),
        named("installed since the game was last started"),
    ),
    word(
        "is:workshop",
        named("From the Workshop"),
        named("from the Workshop"),
    ),
    word(
        "is:local",
        named("Local"),
        named("in the game's Mods folder"),
    ),
    word("is:git", named("Git checkout"), named("a git checkout")),
    word("has:code", named("Has code"), named("ships compiled code")),
    word(
        "is:outdated",
        named("Outdated"),
        named("doesn't list the installed game version"),
    ),
    word(
        "is:recent",
        named("Updated this week"),
        named("updated by Steam in the last week"),
    ),
    word(
        MISSING_DEPS,
        named("Missing requirements"),
        named("needs a mod that isn't installed"),
    ),
    word(NOTE, named("With a note"), named("has your note or tags")),
    word(
        ERRORS,
        named("With errors"),
        named("has a problem that can break a game"),
    ),
    word(
        WARNINGS,
        named("With warnings"),
        named("has a warning worth a look"),
    ),
    word(
        CONFLICT,
        named("Sharing textures"),
        named("ships a texture another active mod also ships"),
    ),
    word(
        REPLACED,
        named("Replacement available"),
        named("has a suggested replacement in the community database"),
    ),
    word(
        UPDATED,
        named("Update waiting"),
        named("Steam or Git has a newer version"),
    ),
    word(
        PLAYERS_OK,
        named("Considered working by players"),
        named("70% or more of the players who answered say it works on this game version"),
    ),
    word(
        "is:duplicate",
        named("Installed twice"),
        named("installed more than once"),
    ),
    word(
        "is:changed",
        named("Changed"),
        named("moved or activated since the last save"),
    ),
    word(
        IN_SEARCH,
        named("Found by Find"),
        named("has matches in Find in files' last search"),
    ),
];

/// The words that take a value after the colon, for `--describe` and the filter's help.
pub const VALUED: &[(&str, &str)] = &[
    ("author:", named("by this author")),
    ("tag:", named("has this tag")),
    ("version:", named("the newest game version it lists")),
    (
        "older:",
        named("last updated on the Workshop this many years ago or more"),
    ),
    ("patches:", named("patches this method of the game")),
    (IN_LIST, named("in this kept list (spaces written as -)")),
    ("is:active", named("the load order only")),
    ("is:inactive", named("the inactive list only")),
];

/// A list's name as `in:list:` takes it: lower case, spaces as `-`.
pub fn list_word(name: &str) -> String {
    let slug: Vec<String> = name.split_whitespace().map(|w| w.to_lowercase()).collect();
    format!("{IN_LIST}{}", slug.join("-"))
}

/// The filter with `word` added, or taken out when it's there: what the menu's items do.
pub fn toggled(filter: &str, word: &str) -> String {
    let mut words: Vec<&str> = filter.split_whitespace().collect();
    match words.iter().position(|w| w.eq_ignore_ascii_case(word)) {
        Some(at) => {
            words.remove(at);
        }
        None => words.push(word),
    }
    words.join(" ")
}

pub fn has_word(filter: &str, word: &str) -> bool {
    filter
        .split_whitespace()
        .any(|w| w.eq_ignore_ascii_case(word))
}

/// Whether the filter bar shows `word` as a pill: any word the filter reads as more than plain
/// text, with or without `!` in front (RimStack's `offers::is_term`). A word missing its value
/// (`author:`) or with one the filter can't read (`older:soon`) stays plain text.
pub fn is_term(word: &str) -> bool {
    let lower = word.to_lowercase();
    let bare = lower.strip_prefix('!').unwrap_or(&lower);
    !bare.is_empty() && !matches!(term(bare), Term::Text(_))
}

/// A whole filter as the bar shows it: its terms as pills, in order and once each, and the plain
/// text left for the box.
pub fn split(text: &str) -> (Vec<String>, String) {
    let mut pills: Vec<String> = Vec::new();
    let mut typed: Vec<&str> = Vec::new();
    for word in text.split_whitespace() {
        if !is_term(word) {
            typed.push(word);
        } else if !pills.iter().any(|p| p.eq_ignore_ascii_case(word)) {
            pills.push(word.to_lowercase());
        }
    }
    (pills, typed.join(" "))
}

/// The whole filter from its pills and what's typed after them.
pub fn compose(pills: &[String], typed: &str) -> String {
    let typed = typed.trim();
    let mut words: Vec<&str> = pills.iter().map(String::as_str).collect();
    if !typed.is_empty() {
        words.push(typed);
    }
    words.join(" ")
}

/// What typing in the box does, as RimStack's filter does it: every finished word (one a space
/// follows) the filter reads as a term becomes a pill; the word still being typed stays in the
/// box. The box's new text when a word was lifted out of it.
pub fn lift(pills: &mut Vec<String>, typed: &str) -> Option<String> {
    let words: Vec<&str> = typed.split(' ').collect();
    let last = words.len().saturating_sub(1);
    let finished = |at: usize, w: &str| at < last && is_term(w);
    if !words.iter().enumerate().any(|(at, w)| finished(at, w)) {
        return None;
    }
    let mut kept: Vec<&str> = Vec::new();
    for (at, word) in words.iter().enumerate() {
        if !finished(at, word) {
            kept.push(word);
        } else if !pills.iter().any(|p| p.eq_ignore_ascii_case(word)) {
            pills.push(word.to_lowercase());
        }
    }
    // A lifted word leaves its space behind: one space between what's left is enough.
    let rest: Vec<&str> = kept
        .iter()
        .enumerate()
        .filter(|(at, w)| !w.is_empty() || *at + 1 == kept.len())
        .map(|(_, w)| *w)
        .collect();
    Some(rest.join(" ").trim_start().to_string())
}

/// Puts `text` in the Mods filter: its terms as pills, the rest in the box, both lists filtered.
pub fn set(app: &mut App, text: &str) {
    let (pills, typed) = split(text);
    app.filter_pills = pills;
    // In place, so a focused box keeps its focus (a new `TextEdit` starts unfocused).
    app.filter.replace_text(typed);
    apply(app);
}

/// The box was typed in (view state, as typing is): finished terms become pills.
pub fn typed(app: &mut App) {
    if let Some(rest) = lift(&mut app.filter_pills, &app.filter.text) {
        app.filter.replace_text(rest);
    }
    apply(app);
    crate::inactive::sync(app);
}

/// Takes one pill out, leaving what's typed as it is. Whether it was there.
pub fn remove(app: &mut App, word: &str) -> bool {
    let before = app.filter_pills.len();
    app.filter_pills
        .retain(|p| !p.eq_ignore_ascii_case(word.trim()));
    let removed = app.filter_pills.len() != before;
    if removed {
        apply(app);
    }
    removed
}

/// Adds one pill (once), leaving what's typed as it is.
pub fn add(app: &mut App, word: &str) {
    if !app
        .filter_pills
        .iter()
        .any(|p| p.eq_ignore_ascii_case(word))
    {
        app.filter_pills.push(word.to_lowercase());
        apply(app);
    }
}

fn apply(app: &mut App) {
    let text = compose(&app.filter_pills, &app.filter.text);
    app.mods.set_filter(&text);
}

const YEAR_SECS: u64 = 365 * 24 * 3600;
const WEEK_SECS: u64 = 7 * 24 * 3600;

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[derive(Clone, Debug, PartialEq)]
enum Term {
    /// Looked for in the name, author, package ID, category and tags.
    Text(String),
    Author(String),
    Tag(String),
    Version(String),
    Patches(String),
    /// `older:N`: updated at this second or before.
    Older(u64),
    Workshop,
    Local,
    Git,
    Leftover,
    Code,
    Outdated,
    PlayersOk,
    Recent,
    Changed,
    Duplicate,
    Searched,
    Side(Side),
    /// A set the app worked out and handed over (`Mods::set_marked`), by its word.
    Marked(String),
}

/// A parsed filter: every term must hold, a left-out one must not.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    terms: Vec<(bool, Term)>,
}

impl Filter {
    pub fn parse(text: &str) -> Filter {
        let terms = text
            .to_lowercase()
            .split_whitespace()
            .filter_map(|word| match word.strip_prefix('!') {
                Some("") => None,
                Some(rest) => Some((true, term(rest))),
                None => Some((false, term(word))),
            })
            .collect();
        Filter { terms }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    fn wants(&self, wanted: &Term) -> bool {
        self.terms.iter().any(|(_, t)| t == wanted)
    }

    /// The marked sets this filter reads, by word: what `crate::inactive::sync` works out.
    pub fn marked_words(&self) -> impl Iterator<Item = &str> {
        self.terms.iter().filter_map(|(_, t)| match t {
            Term::Marked(word) => Some(word.as_str()),
            _ => None,
        })
    }

    pub fn admits(&self, uid: u32, m: &Mod, side: Side, mods: &Mods, worked: &Worked) -> bool {
        self.terms
            .iter()
            .all(|(left_out, t)| holds(t, uid, m, side, mods, worked) != *left_out)
    }
}

fn term(word: &str) -> Term {
    let valued = |prefix: &str| word.strip_prefix(prefix).filter(|v| !v.is_empty());
    if let Some(name) = valued("author:") {
        return Term::Author(name.into());
    }
    if let Some(tag) = valued("tag:") {
        return Term::Tag(tag.into());
    }
    if let Some(version) = valued("version:") {
        return Term::Version(version.into());
    }
    if let Some(method) = valued("patches:") {
        return Term::Patches(method.into());
    }
    if let Some(years) = valued("older:").and_then(|y| y.parse::<u64>().ok()) {
        return Term::Older(now_secs().saturating_sub(years.saturating_mul(YEAR_SECS)));
    }
    if valued(IN_LIST).is_some() {
        return Term::Marked(word.into());
    }
    match word {
        "is:workshop" => Term::Workshop,
        "is:local" => Term::Local,
        "is:git" => Term::Git,
        "is:leftover" => Term::Leftover,
        "has:code" => Term::Code,
        "is:outdated" => Term::Outdated,
        PLAYERS_OK => Term::PlayersOk,
        "is:recent" => Term::Recent,
        "is:changed" => Term::Changed,
        "is:duplicate" => Term::Duplicate,
        "is:active" => Term::Side(Side::Active),
        "is:inactive" => Term::Side(Side::Inactive),
        w if w == IN_SEARCH => Term::Searched,
        w if [
            NEW,
            NOTE,
            MISSING_DEPS,
            ERRORS,
            WARNINGS,
            CONFLICT,
            UPDATED,
            REPLACED,
        ]
        .contains(&w) =>
        {
            Term::Marked(w.into())
        }
        _ => Term::Text(word.into()),
    }
}

fn holds(t: &Term, uid: u32, m: &Mod, side: Side, mods: &Mods, worked: &Worked) -> bool {
    let lower = |s: &str| s.to_lowercase();
    match t {
        Term::Text(w) => {
            lower(&m.name).contains(w)
                || lower(&m.author).contains(w)
                || lower(&m.id).contains(w)
                || lower(m.category.label()).contains(w)
                || m.tags.iter().any(|t| lower(t).contains(w))
        }
        Term::Author(a) => lower(&m.author).contains(a),
        Term::Tag(wanted) => m.tags.iter().any(|t| lower(t).starts_with(wanted)),
        Term::Version(v) => m.latest_game.starts_with(v.as_str()),
        Term::Patches(p) => m.patched.iter().any(|at| at.contains(p)),
        Term::Older(cutoff) => m.updated.is_some_and(|at| at <= *cutoff),
        Term::Workshop => m.workshop,
        Term::Local => m.local,
        Term::Git => m.git,
        Term::Leftover => m.leftover,
        Term::Code => m.code,
        Term::Outdated => mods.is_advisory(m),
        Term::PlayersOk => mods.players_say_works(m),
        Term::Recent => m
            .updated
            .is_some_and(|at| at >= now_secs().saturating_sub(WEEK_SECS)),
        Term::Changed => worked.changed.contains(&uid),
        Term::Duplicate => worked.duplicates.contains(&uid),
        Term::Searched => mods.searched().contains(&uid),
        Term::Side(only) => side == *only,
        Term::Marked(word) => mods.is_marked(word, uid),
    }
}

/// What some words need worked out over every mod first, once per refresh and only when the
/// filter asks.
#[derive(Default)]
pub struct Worked {
    changed: HashSet<u32>,
    duplicates: HashSet<u32>,
}

impl Worked {
    pub fn of(filter: &Filter, mods: &Mods) -> Worked {
        let mut worked = Worked::default();
        if filter.wants(&Term::Changed) {
            worked.changed = changed(mods.list(Side::Active), mods.saved());
        }
        if filter.wants(&Term::Duplicate) {
            let mut by_key: HashMap<String, Vec<u32>> = HashMap::new();
            for side in Side::ALL {
                for &uid in mods.list(side) {
                    if let Some(m) = mods.get(uid).filter(|m| !m.id.is_empty()) {
                        by_key.entry(rule_key(m)).or_default().push(uid);
                    }
                }
            }
            worked.duplicates = by_key
                .into_values()
                .filter(|uids| uids.len() > 1)
                .flatten()
                .collect();
        }
        worked
    }
}

/// The mods activated since the save, and those moved: outside the longest run that kept its
/// order, as `Mods::changes` counts them.
fn changed(now: &[u32], saved: &[u32]) -> HashSet<u32> {
    let was_at: HashMap<u32, usize> = saved.iter().enumerate().map(|(i, &u)| (u, i)).collect();
    let mut out: HashSet<u32> = now
        .iter()
        .copied()
        .filter(|u| !was_at.contains_key(u))
        .collect();
    let kept: Vec<(u32, usize)> = now
        .iter()
        .filter_map(|u| Some((*u, *was_at.get(u)?)))
        .collect();
    let stayed = longest_rising(&kept.iter().map(|(_, at)| *at).collect::<Vec<_>>());
    out.extend(
        kept.iter()
            .enumerate()
            .filter(|(i, _)| !stayed.contains(i))
            .map(|(_, (u, _))| *u),
    );
    out
}

/// The positions in `values` of one longest strictly rising run (patience sorting, kept).
fn longest_rising(values: &[usize]) -> HashSet<usize> {
    let mut tails: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; values.len()];
    for (i, &v) in values.iter().enumerate() {
        let at = tails.partition_point(|&t| values[t] < v);
        before[i] = at.checked_sub(1).map(|p| tails[p]);
        if at == tails.len() {
            tails.push(i);
        } else {
            tails[at] = i;
        }
    }
    let mut out = HashSet::new();
    let mut at = tails.last().copied();
    while let Some(i) = at {
        out.insert(i);
        at = before[i];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rimstack_core::mods::demo;

    fn mods() -> Mods {
        let mut all = demo::generate(30);
        for (i, m) in all.iter_mut().enumerate() {
            m.id = format!("test.mod{i}");
            m.workshop = i % 2 == 0;
            m.local = i % 2 == 1;
            m.code = i % 3 == 0;
        }
        let inactive = all.split_off(10);
        let mut built = Mods::new(all, inactive);
        // These tests are about what the words match, not how a list with none looks.
        built.set_hide_left_out(true);
        built
    }

    fn shown(mods: &Mods, side: Side) -> Vec<String> {
        mods.rows(side)
            .iter()
            .filter_map(|r| match r {
                crate::model::Row::Mod(u) => Some(mods.get(*u).unwrap().id.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_menu_word_is_a_word_the_filter_knows() {
        for w in WORDS {
            let parsed = Filter::parse(w.word);
            assert!(
                !matches!(parsed.terms[0].1, Term::Text(_)),
                "{} would be read as plain text",
                w.word
            );
        }
        for (w, _) in VALUED {
            let given = format!("{w}1");
            let parsed = Filter::parse(&given);
            assert!(
                !matches!(parsed.terms[0].1, Term::Text(_)) || w.starts_with("is:"),
                "{w}"
            );
        }
    }

    #[test]
    fn source_and_code_words_keep_and_leave_out() {
        let mut m = mods();
        m.set_filter("is:workshop has:code");
        assert!(
            shown(&m, Side::Inactive)
                .iter()
                .all(|id| { id.trim_start_matches("test.mod").parse::<usize>().unwrap() % 6 == 0 })
        );
        m.set_filter("!is:workshop is:inactive");
        assert!(shown(&m, Side::Active).is_empty());
        assert_eq!(shown(&m, Side::Inactive).len(), 10);
    }

    #[test]
    fn marked_words_read_what_the_app_handed_over() {
        let mut m = mods();
        let uid = m.list(Side::Inactive)[3];
        m.set_marked(NEW, HashSet::from([uid]));
        m.set_filter("is:new");
        assert_eq!(m.matched(Side::Inactive), 1);
        assert_eq!(m.matched(Side::Active), 0);
        m.set_filter("!is:new");
        assert_eq!(m.matched(Side::Inactive), 19);
    }

    #[test]
    fn changed_is_activated_or_moved_not_every_shifted_mod() {
        let saved = [1, 2, 3, 4, 5];
        let now = [5, 1, 2, 3, 4, 9];
        let got = changed(&now, &saved);
        assert_eq!(got, HashSet::from([5, 9]));
    }

    #[test]
    fn terms_become_pills_and_plain_words_stay_typed() {
        assert!(is_term("is:new") && is_term("!IS:Workshop") && is_term("author:ann"));
        assert!(is_term("older:2") && is_term("in:list:medieval-run") && is_term("is:active"));
        assert!(!is_term("author:") && !is_term("older:soon") && !is_term("fluffy"));
        assert!(!is_term("!") && !is_term(""));
        let (pills, typed) = split("fluffy is:new  weapons !has:code is:new");
        assert_eq!(pills, ["is:new", "!has:code"]);
        assert_eq!(typed, "fluffy weapons");
        assert_eq!(compose(&pills, " fluffy "), "is:new !has:code fluffy");
        assert_eq!(compose(&[], ""), "");
    }

    #[test]
    fn typing_lifts_a_term_only_once_a_space_finishes_it() {
        let mut pills = Vec::new();
        assert_eq!(lift(&mut pills, "is:new"), None);
        assert_eq!(lift(&mut pills, "fluffy"), None);
        assert_eq!(lift(&mut pills, "is:new ").as_deref(), Some(""));
        assert_eq!(pills, ["is:new"]);
        assert_eq!(
            lift(&mut pills, "fluffy author:ann hats").as_deref(),
            Some("fluffy hats")
        );
        assert_eq!(pills, ["is:new", "author:ann"]);
        // A term already a pill isn't added twice; a plain word stays, its space kept.
        assert_eq!(lift(&mut pills, "IS:NEW x").as_deref(), Some("x"));
        assert_eq!(lift(&mut pills, "x is:git ").as_deref(), Some("x "));
        assert_eq!(pills, ["is:new", "author:ann", "is:git"]);
        assert_eq!(lift(&mut pills, "author: x"), None);
    }

    #[test]
    fn a_list_word_writes_spaces_as_dashes() {
        assert_eq!(list_word("Medieval  Run"), "in:list:medieval-run");
        assert_eq!(toggled("fluffy is:new", "IS:NEW"), "fluffy");
        assert_eq!(toggled("fluffy", "is:new"), "fluffy is:new");
    }
}
