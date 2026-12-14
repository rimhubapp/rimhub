//! What a result card and the details column show, worked out on the search's thread from what
//! the source knows (RimStack's `workspace/browse/shown.rs`). Whether an item is installed or
//! queued isn't here: that follows the Downloads queue, so the view asks at every frame.

use rimstack_core::base::elapsed::ago;
use rimstack_core::base::sentence::Sentence;
use rimstack_core::base::translate::named;
use rimstack_core::base::{sizes, versions};
use rimstack_core::rimworld::workshop::{Details, Votes};
use rimstack_core::rimworld::workshopindex::Entry;
use rimstack_core::say;
use rimstack_core::sources::browse::Browse;
use serde::Serialize;

/// One result: a card.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub author: Option<String>,
    /// The game versions it's tagged for, oldest first by their numbers (Steam lists tags in
    /// whatever order the author added them, so `["1.7", "1.6"]` is common).
    pub versions: Vec<String>,
}

impl Row {
    pub fn of(entry: &Entry) -> Row {
        let mut versions: Vec<String> = entry
            .tags
            .iter()
            .filter(|tag| tag.starts_with(|c: char| c.is_ascii_digit()))
            .cloned()
            .collect();
        versions.sort_by_key(|v| versions::numbers(v));
        versions.dedup_by(|a, b| versions::numbers(a) == versions::numbers(b));
        Row {
            id: entry.id.clone(),
            title: entry.title.clone(),
            author: entry.author.clone(),
            versions,
        }
    }

    /// The version a card names: the newest of the versions being filtered for that it has,
    /// else its newest. A mod for 1.6 and 1.7 found by filtering for 1.6 says "for 1.6".
    pub fn version_for(&self, filtered: &[String]) -> Option<&str> {
        let same = |a: &str, b: &str| versions::numbers(a) == versions::numbers(b);
        self.versions
            .iter()
            .rev()
            .find(|v| filtered.iter().any(|f| same(v, f)))
            .or_else(|| self.versions.last())
            .map(String::as_str)
    }
}

/// The rows of the ids the source knows, in their order.
pub fn rows_of(source: &dyn Browse, ids: &[String]) -> Vec<Row> {
    ids.iter()
        .filter_map(|id| source.entry(id))
        .map(|entry| Row::of(&entry))
        .collect()
}

/// Steam shows its score of 0 to 1 as 0 to 5 stars; nothing without votes.
pub fn stars_of(votes: Option<Votes>) -> Vec<bool> {
    let Some(votes) = votes.filter(|v| v.up + v.down > 0) else {
        return Vec::new();
    };
    let filled = (votes.score.clamp(0.0, 1.0) * 5.0).round() as usize;
    (0..5).map(|at| at < filled).collect()
}

/// The opened item.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub id: String,
    pub title: String,
    pub author: Option<String>,
    pub versions: Vec<String>,
    /// False when Steam couldn't be asked: only what the database holds is filled.
    pub loaded: bool,
    pub updated: u64,
    pub problem: Option<String>,
    /// Raw Steam BBCode, including the pictures the gallery can open.
    pub description: String,
    pub description_text: String,
    /// Label and value: visitors, subscribers, favourites.
    pub stats: Vec<(String, String)>,
    /// Size, created, updated, votes: each a sentence.
    pub(crate) facts: Vec<Sentence>,
    pub(crate) votes: Option<(u64, u64)>,
    pub banned: bool,
    pub collection: bool,
    /// A collection's Workshop item ids, in its order.
    pub items: Vec<String>,
    pub preview_url: String,
    /// Only with the key.
    pub screenshot_urls: Vec<String>,
    pub stars: Vec<bool>,
    pub requires: Vec<Row>,
    /// "2 requirements aren't in the database, so they aren't added".
    pub(crate) unknown: usize,
    /// The expansions it needs, by name where known.
    pub dlc: Vec<String>,
}

fn capital(said: String) -> String {
    let mut chars = said.chars();
    chars
        .next()
        .map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

fn number(n: u64) -> String {
    crate::ui::logs::thousands(usize::try_from(n).unwrap_or(usize::MAX))
}

impl Shown {
    pub fn description_preview(&self) -> Option<&str> {
        super::description::preview(&self.description_text)
    }

    pub fn has_facts(&self) -> bool {
        !self.facts.is_empty() || self.votes.is_some()
    }

    pub fn unknown_said(&self) -> Option<String> {
        (self.unknown > 0).then(|| {
            crate::tr_n!(
                self.unknown,
                "{} requirement isn't in the database, so it isn't added",
                "{} requirements aren't in the database, so they aren't added"
            )
        })
    }

    pub fn facts(&self) -> impl Iterator<Item = String> + '_ {
        self.facts
            .iter()
            .map(|fact| capital(crate::language::put(fact)))
            .chain(self.votes.map(|(n, liked)| {
                crate::tr_count!(
                    usize::try_from(n).unwrap_or(usize::MAX),
                    "{} vote, {}% up",
                    "{} votes, {}% up",
                    number(n),
                    liked
                )
            }))
    }

    pub fn of(
        entry: &Entry,
        source: &dyn Browse,
        details: Option<&Details>,
        problem: Option<String>,
        now: u64,
    ) -> Shown {
        let requires_ids = source.requires(&entry.id).unwrap_or_default();
        let requires = rows_of(source, &requires_ids);
        let known: Vec<&str> = requires.iter().map(|r| r.id.as_str()).collect();
        let unknown = entry
            .requires
            .iter()
            .filter(|id| !known.contains(&id.as_str()))
            .count();
        let row = Row::of(entry);
        let mut facts = Vec::new();
        let mut stats = Vec::new();
        if let Some(d) = details {
            stats = vec![
                (named("Unique visitors").into(), number(d.views)),
                (named("Current subscribers").into(), number(d.subscriptions)),
                (named("Current favourites").into(), number(d.favorited)),
            ];
            if d.size > 0 {
                facts.push(Sentence::Plain(sizes::of_bytes(d.size).to_string()));
            }
            if d.created > 0 {
                let when = ago(now.saturating_sub(d.created));
                facts.push(say!("Created {}", when.inside()));
            }
            if d.updated > 0 {
                let when = ago(now.saturating_sub(d.updated));
                facts.push(say!("Updated {}", when.inside()));
            }
        }
        Shown {
            id: row.id,
            title: details
                .map(|d| d.title.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or(row.title),
            author: row.author,
            versions: row.versions,
            loaded: details.is_some(),
            updated: details.map_or(0, |d| d.updated),
            problem,
            description: details.map_or_else(String::new, |d| d.description.clone()),
            description_text: details.map_or_else(String::new, |d| {
                super::description::plain_text(&d.description)
            }),
            stats,
            facts,
            votes: details
                .and_then(|d| d.votes)
                .filter(|v| v.up + v.down > 0)
                .map(|v| (v.up + v.down, ((v.score * 100.0).round() as u64).min(100))),
            banned: details.is_some_and(|d| d.banned),
            collection: details.is_some_and(|d| d.collection),
            items: details.map_or_else(Vec::new, |d| d.children.clone()),
            preview_url: details.map_or_else(String::new, |d| d.preview_url.clone()),
            screenshot_urls: details.map_or_else(Vec::new, |d| d.screenshots.clone()),
            stars: stars_of(details.and_then(|d| d.votes)),
            requires,
            unknown,
            dlc: entry
                .dlc
                .iter()
                .map(|id| source.app_name(id).unwrap_or_else(|| id.clone()))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stars_are_five_fill_states_from_the_score_and_none_without_votes() {
        let stars = |up, down, score| stars_of(Some(Votes { up, down, score }));
        assert_eq!(stars(9, 1, 0.9), [true; 5]);
        assert_eq!(stars(5, 5, 0.5), [true, true, true, false, false]);
        assert!(stars(0, 0, 0.0).is_empty() && stars_of(None).is_empty());
    }

    fn tagged(tags: &[&str]) -> Row {
        Row::of(&Entry {
            id: "1".into(),
            title: "Made-up".into(),
            author: None,
            package_id: None,
            tags: tags.iter().map(|t| t.to_string()).collect(),
            requires: Vec::new(),
            dlc: Vec::new(),
        })
    }

    #[test]
    fn versions_are_sorted_by_their_numbers_not_steams_order() {
        let row = tagged(&["1.7", "Mod", "1.10", "1.6", "1.6"]);
        assert_eq!(row.versions, ["1.6", "1.7", "1.10"]);
        assert_eq!(tagged(&["Mod"]).versions, Vec::<String>::new());
    }

    #[test]
    fn a_card_names_the_version_filtered_for_else_the_newest() {
        let row = tagged(&["1.7", "1.6"]);
        assert_eq!(row.version_for(&[]), Some("1.7"));
        assert_eq!(row.version_for(&["1.6".into()]), Some("1.6"));
        assert_eq!(row.version_for(&["1.7".into()]), Some("1.7"));
        // Several filtered: the newest of those it has.
        let both = ["1.6".to_string(), "1.7".to_string()];
        assert_eq!(row.version_for(&both), Some("1.7"));
        // A filter it doesn't match (a tag, or a version it lacks) falls back to its newest.
        assert_eq!(row.version_for(&["1.5".into(), "Mod".into()]), Some("1.7"));
        assert_eq!(tagged(&["Mod"]).version_for(&["1.6".into()]), None);
    }
}
