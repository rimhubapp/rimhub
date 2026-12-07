//! Reading a paste: each word is a Workshop link or id, a Git link, or not understood. Core's
//! own readers decide which (`workshop::ids_in`, `git::links_in`), so RimHub and RimStack agree
//! on what a link is.

use rimstack_core::rimworld::workshop;
use rimstack_core::sources::git;
use serde::Serialize;

use super::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    New,
    Installed,
    /// Pasted more than once: only the first counts.
    Repeated,
    /// Already waiting or running in the queue.
    Queued,
    /// Steam said nothing of it.
    Unknown,
}

impl Standing {
    pub fn label(self) -> &'static str {
        match self {
            Standing::New => "New",
            Standing::Installed => "Installed",
            Standing::Repeated => "Duplicate",
            Standing::Queued => "In the queue",
            Standing::Unknown => "Not on Steam",
        }
    }
}

/// One line of what the paste was understood as.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pasted {
    pub kind: Kind,
    /// The Workshop id, or the Git link.
    pub source: String,
    /// What Steam calls it, once asked.
    pub title: Option<String>,
    /// A collection's item count, once asked.
    pub children: Option<usize>,
    pub standing: Standing,
}

impl Pasted {
    /// The folder it installs into: a Workshop id, or the repository's name.
    pub fn folder(&self) -> String {
        match self.kind {
            Kind::Git => git_folder(&self.source),
            _ => self.source.clone(),
        }
    }

    /// `owner/repo` for a Git link, `#id` for a Workshop id.
    pub fn shown_source(&self) -> String {
        match self.kind {
            Kind::Git => self
                .source
                .split('/')
                .skip(3)
                .collect::<Vec<_>>()
                .join("/"),
            _ => format!("Workshop #{}", self.source),
        }
    }
}

/// The folder `git::clone` makes for `link`.
pub fn git_folder(link: &str) -> String {
    link.rsplit('/').next().unwrap_or_default().to_string()
}

/// Every word in order, repeats marked; the second list is the words that weren't links.
pub fn parse(text: &str) -> (Vec<Pasted>, Vec<String>) {
    let mut found: Vec<Pasted> = Vec::new();
    let mut not_understood = Vec::new();
    let words = text.split(|c: char| c.is_whitespace() || c == ',' || c == ';');
    for word in words.filter(|w| !w.is_empty()) {
        let (kind, source) = if let Some(link) = git::links_in(word).into_iter().next() {
            (Kind::Git, link)
        } else if let Some(id) = workshop::ids_in(word).into_iter().next() {
            (Kind::Workshop, id)
        } else {
            if !not_understood.iter().any(|w: &String| w == word) {
                not_understood.push(word.to_string());
            }
            continue;
        };
        let repeated = found.iter().any(|p| p.source == source);
        found.push(Pasted {
            kind,
            source,
            title: None,
            children: None,
            standing: if repeated {
                Standing::Repeated
            } else {
                Standing::New
            },
        });
    }
    (found, not_understood)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mixed_paste_is_read_in_order_with_repeats_and_strays_marked() {
        let text = "https://steamcommunity.com/sharedfiles/filedetails/?id=2009463077\n\
                    818773962, https://github.com/ann/Roads.git\t\
                    https://steamcommunity.com/workshop/filedetails/?id=2009463077&searchtext= \
                    hello 1234";
        let (found, stray) = parse(text);
        let summary: Vec<(Kind, &str, Standing)> = found
            .iter()
            .map(|p| (p.kind, p.source.as_str(), p.standing))
            .collect();
        assert_eq!(
            summary,
            [
                (Kind::Workshop, "2009463077", Standing::New),
                (Kind::Workshop, "818773962", Standing::New),
                (Kind::Git, "https://github.com/ann/Roads", Standing::New),
                (Kind::Workshop, "2009463077", Standing::Repeated),
            ]
        );
        assert_eq!(stray, ["hello", "1234"], "too short to be a Workshop id");
        assert_eq!(found[2].folder(), "Roads");
        assert_eq!(found[2].shown_source(), "ann/Roads");
    }
}
