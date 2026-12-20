//! The filters at the side and the sort menu, as RimStack has them (`workspace/browse/sidebar.rs`
//! and `sorts.rs`): what the player ticked, each row's count where the source can count, the
//! chips over the results, and the sorts the source in use offers.

use rimstack_core::base::translate::named;
use rimstack_core::base::versions;
use rimstack_core::rimworld::workshopsearch::{Counts, Filters};
use rimstack_core::sources::browse::{Catalog, Sort};
use serde::Serialize;

const TYPES: [&str; 3] = [named("Mod"), named("Translation"), named("Scenario")];

const TAG: &str = "tag:";
const DLC: &str = "dlc:";
const OWNED: &str = "owned";
const INCOMPATIBLE: &str = "incompatible";

/// What the player ticked at the side.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Picked {
    pub include_tags: Vec<String>,
    pub exclude_tags: Vec<String>,
    pub include_dlc: Vec<String>,
    pub exclude_dlc: Vec<String>,
    pub hide_unowned: bool,
    pub show_incompatible: bool,
}

/// Ticks `value` into `into` (or out of it, ticked again), and out of the other sign's list.
fn toggled(into: &mut Vec<String>, other: &mut Vec<String>, value: &str) {
    other.retain(|v| !v.eq_ignore_ascii_case(value));
    match into.iter().position(|v| v.eq_ignore_ascii_case(value)) {
        Some(at) => {
            into.remove(at);
        }
        None => into.push(value.to_string()),
    }
}

impl Picked {
    pub fn tag(&mut self, tag: &str, include: bool) {
        match include {
            true => toggled(&mut self.include_tags, &mut self.exclude_tags, tag),
            false => toggled(&mut self.exclude_tags, &mut self.include_tags, tag),
        }
    }

    pub fn dlc(&mut self, app: &str, include: bool) {
        match include {
            true => toggled(&mut self.include_dlc, &mut self.exclude_dlc, app),
            false => toggled(&mut self.exclude_dlc, &mut self.include_dlc, app),
        }
    }

    /// A chip's id: `tag:Mod`, `dlc:1826140`, `owned` or `incompatible`. False when it named
    /// nothing ticked.
    pub fn clear(&mut self, id: &str) -> bool {
        let before = self.clone();
        if let Some(tag) = id.strip_prefix(TAG) {
            self.include_tags.retain(|v| !v.eq_ignore_ascii_case(tag));
            self.exclude_tags.retain(|v| !v.eq_ignore_ascii_case(tag));
        } else if let Some(app) = id.strip_prefix(DLC) {
            self.include_dlc.retain(|v| v != app);
            self.exclude_dlc.retain(|v| v != app);
        } else if id == OWNED {
            self.hide_unowned = false;
        } else if id == INCOMPATIBLE {
            self.show_incompatible = false;
        }
        *self != before
    }

    pub fn filters(&self, owned_dlc: Option<Vec<String>>) -> Filters {
        Filters {
            include_tags: self.include_tags.clone(),
            exclude_tags: self.exclude_tags.clone(),
            include_dlc: self.include_dlc.clone(),
            exclude_dlc: self.exclude_dlc.clone(),
            owned_dlc: owned_dlc.filter(|_| self.hide_unowned),
            // Installed items are hidden in the rows already loaded (`Switch::HideInstalled`), so a
            // flip of the switch asks Steam nothing.
            installed: None,
            show_incompatible: self.show_incompatible,
        }
    }
}

/// One row at the side: a type, a game version or an expansion.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Facet {
    pub id: String,
    pub label: String,
    /// `None` where the source can't count (Steam with the key).
    pub count: Option<usize>,
    pub include: bool,
    pub exclude: bool,
}

/// A filter in use, shown over the results with a way to clear it.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Chip {
    pub id: String,
    pub label: String,
    pub exclude: bool,
}

#[derive(Serialize, Debug, Clone, PartialEq, Default)]
pub struct Sidebar {
    pub types: Vec<Facet>,
    pub versions: Vec<Facet>,
    pub dlc: Vec<Facet>,
    pub chips: Vec<Chip>,
    total: Option<usize>,
    pub counted: bool,
    pub filtered: bool,
    pub searched: bool,
}

fn has(list: &[String], value: &str) -> bool {
    list.iter().any(|v| v.eq_ignore_ascii_case(value))
}

impl Sidebar {
    pub fn found(&self) -> String {
        self.total.map_or_else(String::new, |total| {
            crate::tr_count!(
                total,
                "{} result",
                "{} results",
                crate::ui::logs::thousands(total)
            )
        })
    }

    pub fn of(
        counts: Option<&Counts>,
        catalog: &Catalog,
        picked: &Picked,
        game: Option<&str>,
        searched: bool,
        total: usize,
    ) -> Sidebar {
        let in_tags = |tag: &str| {
            counts.map(|c| {
                c.tags
                    .iter()
                    .find(|(t, _)| t.eq_ignore_ascii_case(tag))
                    .map_or(0, |(_, n)| *n)
            })
        };
        let in_dlc =
            |app: &str| counts.map(|c| c.dlc.iter().find(|(a, _)| a == app).map_or(0, |(_, n)| *n));
        let tag_facet = |tag: &str| Facet {
            id: tag.to_string(),
            label: tag.to_string(),
            count: in_tags(tag),
            include: has(&picked.include_tags, tag),
            exclude: has(&picked.exclude_tags, tag),
        };
        let types = TYPES.iter().map(|t| tag_facet(t)).collect();
        // No version newer than the game's own: nobody can play it yet.
        let own = game.map(minor_of);
        let released = |tag: &&String| own.as_ref().is_none_or(|own| !versions::newer(own, tag));
        let mut tags: Vec<String> = catalog.versions.iter().filter(released).cloned().collect();
        let ticked = picked.include_tags.iter().chain(&picked.exclude_tags);
        for tag in own.iter().chain(ticked).filter(|t| is_version(t)) {
            if !has(&tags, tag) {
                tags.push(tag.clone());
            }
        }
        tags.sort_by_key(|tag| versions::numbers(tag));
        let versions = tags.iter().map(|tag| tag_facet(tag)).collect();
        let named = |app: &str| {
            catalog
                .dlc
                .iter()
                .find(|(id, _)| id == app)
                .map_or_else(|| app.to_string(), |(_, name)| name.clone())
        };
        let mut apps: Vec<String> = catalog.dlc.iter().map(|(id, _)| id.clone()).collect();
        let counted = counts
            .into_iter()
            .flat_map(|c| c.dlc.iter().map(|(a, _)| a));
        let ticked = picked.include_dlc.iter().chain(&picked.exclude_dlc);
        for app in counted.chain(ticked) {
            if !apps.contains(app) {
                apps.push(app.clone());
            }
        }
        let mut dlc: Vec<(String, String)> = apps.iter().map(|a| (a.clone(), named(a))).collect();
        dlc.sort_by_key(|(_, name)| name.to_lowercase());
        let dlc = dlc
            .into_iter()
            .map(|(app, name)| Facet {
                label: name,
                count: in_dlc(&app),
                include: picked.include_dlc.contains(&app),
                exclude: picked.exclude_dlc.contains(&app),
                id: app,
            })
            .collect();
        let mut chips = Vec::new();
        for (tags, exclude) in [(&picked.include_tags, false), (&picked.exclude_tags, true)] {
            for tag in tags {
                chips.push(chip(format!("{TAG}{tag}"), tag.clone(), exclude));
            }
        }
        for (apps, exclude) in [(&picked.include_dlc, false), (&picked.exclude_dlc, true)] {
            for app in apps {
                chips.push(chip(format!("{DLC}{app}"), named(app), exclude));
            }
        }
        if picked.hide_unowned {
            let label = named("Only expansions I own").to_string();
            chips.push(chip(OWNED.into(), label, false));
        }
        if picked.show_incompatible {
            let label = named("Showing incompatible items").to_string();
            chips.push(chip(INCOMPATIBLE.into(), label, false));
        }
        Sidebar {
            types,
            versions,
            dlc,
            filtered: !chips.is_empty(),
            chips,
            total: Some(total),
            counted: counts.is_some(),
            searched,
        }
    }
}

fn minor_of(game: &str) -> String {
    let numbers = versions::numbers(game);
    match numbers.as_slice() {
        [major, minor, ..] => format!("{major}.{minor}"),
        _ => game.to_string(),
    }
}

fn is_version(tag: &str) -> bool {
    tag.starts_with(|c: char| c.is_ascii_digit())
}

fn chip(id: String, label: String, exclude: bool) -> Chip {
    Chip { id, label, exclude }
}

/// Steam ranks by votes within any window of days, as its own Workshop pages do.
const SORTS: [(&str, Sort); 11] = [
    ("relevance", Sort::Relevance),
    ("trending1", Sort::Trending { days: 1 }),
    ("trending7", Sort::Trending { days: 7 }),
    ("trending30", Sort::Trending { days: 30 }),
    ("trending90", Sort::Trending { days: 90 }),
    ("trending180", Sort::Trending { days: 180 }),
    ("trending365", Sort::Trending { days: 365 }),
    ("popular-all", Sort::MostPopular),
    ("subscribed", Sort::MostSubscribed),
    ("recent", Sort::MostRecent),
    ("updated", Sort::LastUpdated),
];

pub fn sort_of(id: &str) -> Option<Sort> {
    SORTS
        .iter()
        .find(|(known, _)| *known == id)
        .map(|(_, sort)| *sort)
}

pub fn id_of(sort: Sort) -> &'static str {
    SORTS
        .iter()
        .find(|(_, known)| *known == sort)
        .map_or("relevance", |(id, _)| id)
}

/// The sort ids `--describe` and `workshop_sort` take.
pub fn sort_ids() -> Vec<&'static str> {
    SORTS.iter().map(|(id, _)| *id).collect()
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct SortOffer {
    pub id: &'static str,
    pub label: &'static str,
}

/// "Relevance" reads as the best match with words and as the most popular without.
fn label(sort: Sort, words: bool) -> &'static str {
    match sort {
        Sort::Relevance if words => named("Best match"),
        Sort::Relevance | Sort::MostPopular => named("Popular all time"),
        Sort::Trending { days: 1 } => named("Trending today"),
        Sort::Trending { days: 30 } => named("Popular this month"),
        Sort::Trending { days: 90 } => named("Popular for 3 months"),
        Sort::Trending { days: 180 } => named("Popular for 6 months"),
        Sort::Trending { days: 365 } => named("Popular this year"),
        Sort::Trending { .. } => named("Popular this week"),
        Sort::MostSubscribed => named("Most subscribed"),
        Sort::MostRecent => named("Newest"),
        Sort::LastUpdated => named("Recently updated"),
    }
}

/// The sorts `offered` by the source, in RimStack's order.
pub fn offers(offered: &[Sort], words: bool) -> Vec<SortOffer> {
    SORTS
        .iter()
        // A source that ranks by trend takes any window, not only the ones it lists.
        .filter(|(_, sort)| {
            offered.contains(sort)
                || matches!(sort, Sort::Trending { .. })
                    && offered.iter().any(|o| matches!(o, Sort::Trending { .. }))
        })
        .filter(|(_, sort)| *sort != Sort::Relevance || words)
        .map(|(id, sort)| SortOffer {
            id,
            label: label(*sort, words),
        })
        .collect()
}

/// The player's sort if available, then the best match with words or weekly popularity.
pub fn effective(wanted: &str, offers: &[SortOffer], words: bool) -> &'static str {
    let offered = |id: &str| offers.iter().find(|offer| offer.id == id).map(|o| o.id);
    let defaults = if words {
        ["relevance", "recent"]
    } else {
        ["trending7", "recent"]
    };
    offered(wanted)
        .or_else(|| defaults.into_iter().find_map(offered))
        .or_else(|| offers.first().map(|offer| offer.id))
        .unwrap_or("relevance")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts() -> Counts {
        Counts {
            total: 42_815,
            tags: vec![
                ("1.6".into(), 12_819),
                ("1.5".into(), 9),
                ("Mod".into(), 42_815),
            ],
            dlc: vec![("1826140".into(), 7)],
        }
    }

    fn catalog() -> Catalog {
        Catalog {
            versions: vec!["1.4".into(), "1.6".into(), "1.10".into()],
            dlc: vec![("1826140".into(), "Biotech".into())],
        }
    }

    #[test]
    fn ticking_a_row_twice_clears_it_and_the_other_sign_moves_it() {
        let mut picked = Picked::default();
        picked.tag("Mod", true);
        picked.tag("mod", true);
        assert_eq!(picked, Picked::default());
        picked.tag("1.5", true);
        picked.tag("1.5", false);
        assert_eq!(picked.exclude_tags, ["1.5"]);
        assert!(picked.include_tags.is_empty());
        picked.dlc("1", false);
        assert!(picked.clear("tag:1.5") && picked.clear("dlc:1"));
        assert!(!picked.clear("tag:1.5"));
        assert_eq!(picked, Picked::default());
    }

    #[test]
    fn versions_are_listed_oldest_first_and_no_newer_than_the_game() {
        let mut picked = Picked::default();
        picked.tag("1.6", true);
        picked.tag("1.5", false);
        let side = Sidebar::of(Some(&counts()), &catalog(), &picked, None, true, 12_819);
        let ids: Vec<&str> = side.versions.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["1.4", "1.5", "1.6", "1.10"]);
        assert_eq!(side.versions[0].count, Some(0));
        assert_eq!(side.versions[2].count, Some(12_819));
        assert!(side.versions[2].include && side.versions[1].exclude);
        assert_eq!(side.dlc[0].label, "Biotech");
        assert_eq!(side.found(), "12,819 results");
        let chips: Vec<&str> = side.chips.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(chips, ["1.6", "1.5"]);
        assert!(side.chips[1].exclude);
        let older = Sidebar::of(
            None,
            &catalog(),
            &Picked::default(),
            Some("1.7.4"),
            false,
            1,
        );
        let ids: Vec<&str> = older.versions.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["1.4", "1.6", "1.7"]);
        assert!(older.types.iter().all(|f| f.count.is_none()) && !older.counted);
    }

    #[test]
    fn the_sort_in_use_is_the_players_if_offered_else_the_newest_or_the_best_match() {
        let cache = [Sort::Relevance, Sort::MostRecent, Sort::LastUpdated];
        let words = offers(&cache, true);
        let bare = offers(&cache, false);
        assert_eq!(effective("", &words, true), "relevance");
        assert_eq!(effective("", &bare, false), "recent");
        assert_eq!(effective("updated", &bare, false), "updated");
        assert_eq!(effective("subscribed", &bare, false), "recent");
        assert_eq!(label(Sort::MostPopular, false), "Popular all time");
        for id in sort_ids() {
            assert_eq!(id_of(sort_of(id).unwrap()), id);
        }
        assert_eq!(sort_of("nonsense"), None);
    }
}
