//! Long-form read-only text you can select and copy, with its web links made pressable: a link
//! reads in the kit's link colour, underlines under the pointer, and opens through
//! `Action::OpenLink` (which shows an installed Workshop item in the lists instead).

use std::ops::Range;

use rune::{El, Link, LinkPaint, Span, TextStyle, rich};
use rune_kit::{Kit, TextRole};

use super::{act, open_pending};
use crate::app::{Action, App};

/// Where the web and Steam addresses in `text` are, as byte ranges. A sentence's own punctuation
/// after an address, and a bracket that closes one opened before it, are not part of it.
pub fn urls(text: &str) -> Vec<Range<usize>> {
    const SCHEMES: [&str; 3] = ["https://", "http://", "steam://"];
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let Some(scheme) = SCHEMES
            .iter()
            .filter_map(|s| lower[at..].find(s).map(|i| (i + at, s.len())))
            .min()
        else {
            break;
        };
        let (start, len) = scheme;
        let after_word = text[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let mut end = start
            + text[start..]
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '[' | ']'))
                .unwrap_or(text.len() - start);
        loop {
            let url = &text[start..end];
            let Some(last) = url.chars().next_back() else {
                break;
            };
            let unbalanced_close =
                last == ')' && url.matches(')').count() > url.matches('(').count();
            if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*') || unbalanced_close {
                end -= last.len_utf8();
            } else {
                break;
            }
        }
        if after_word && end > start + len {
            found.push(start..end);
        }
        at = end.max(start + len);
    }
    found
}

/// Text made of `spans`, with `links` (a range and where it goes) and every address found in the
/// rest of it pressable; selectable, and wrapping to its width.
pub fn linked(
    content: String,
    mut spans: Vec<Span>,
    links: Vec<(Range<usize>, String)>,
    k: &Kit,
) -> El {
    let ink = k.role_color(TextRole::Link);
    let mut all = links;
    for found in urls(&content) {
        if all
            .iter()
            .all(|(r, _)| r.end <= found.start || found.end <= r.start)
        {
            let url = content[found.clone()].to_owned();
            all.push((found, url));
        }
    }
    let labels: Vec<_> = all
        .iter()
        .map(|(r, _)| content[r.clone()].to_owned())
        .collect();
    for (range, _) in &all {
        spans.push(Span::new(range.start, range.end).color(ink));
    }
    let mut el = rich(content, spans);
    for ((range, url), label) in all.into_iter().zip(labels) {
        el = el.link(
            Link::new(range, url.clone())
                .href(url)
                .label(label)
                .hover(LinkPaint::new().underline(ink)),
        );
    }
    el.on_link(|s: &mut App, url: &str, tx| {
        act(
            s,
            Action::OpenLink {
                url: url.to_owned(),
            },
        );
        open_pending(s, tx);
    })
    .selectable(true)
}

/// A plain run of text that wraps, selects and has its addresses pressable.
pub fn plain(content: String, style: TextStyle, color: rune::Color, k: &Kit) -> El {
    linked(content, Vec::new(), Vec::new(), k)
        .font(style)
        .color(color)
        .wrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<&str> {
        urls(text).into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn a_plain_address_is_found_whole() {
        assert_eq!(
            found("See https://steamcommunity.com/sharedfiles/filedetails/?id=123 now"),
            ["https://steamcommunity.com/sharedfiles/filedetails/?id=123"]
        );
    }

    #[test]
    fn sentence_punctuation_is_left_off() {
        assert_eq!(found("Go to https://a.example/x."), ["https://a.example/x"]);
        assert_eq!(found("(https://a.example/x), or"), ["https://a.example/x"]);
        assert_eq!(
            found("really? http://a.example/x?!"),
            ["http://a.example/x"]
        );
        assert_eq!(found("<https://a.example/x>"), ["https://a.example/x"]);
    }

    #[test]
    fn parentheses_inside_an_address_stay() {
        assert_eq!(
            found("https://en.wikipedia.org/wiki/Rim_(game)."),
            ["https://en.wikipedia.org/wiki/Rim_(game)"]
        );
        assert_eq!(
            found("(see https://en.wikipedia.org/wiki/Rim_(game))"),
            ["https://en.wikipedia.org/wiki/Rim_(game)"]
        );
    }

    #[test]
    fn two_addresses_and_odd_cases() {
        assert_eq!(
            found("a https://a.example b steam://url/CommunityFilePage/9 c"),
            ["https://a.example", "steam://url/CommunityFilePage/9"]
        );
        assert_eq!(found("HTTPS://A.EXAMPLE/X"), ["HTTPS://A.EXAMPLE/X"]);
        assert!(found("https://").is_empty());
        assert!(found("nothttps://a.example").is_empty());
        assert!(found("no links, only ftp://x.example").is_empty());
    }

    #[test]
    fn bbcode_urls_read_as_links_and_their_text_is_not_searched_twice() {
        use rimstack_core::base::markup::blocks;
        let bare = blocks("[url]https://a.example/x[/url]");
        let run = &bare[0].runs[0];
        assert_eq!(run.link.as_deref(), Some("https://a.example/x"));
        let named = blocks("[url=https://a.example/x]docs[/url] and https://b.example.");
        assert_eq!(named[0].runs[0].text, "docs");
        assert_eq!(
            named[0].runs[0].link.as_deref(),
            Some("https://a.example/x")
        );
        let rest: String = named[0].runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(found(&rest), ["https://b.example"]);
    }
}
