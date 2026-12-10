use rimstack_core::base::markup::{self, Kind};

pub(super) fn plain_text(bbcode: &str) -> String {
    let mut plain = String::new();
    for block in markup::blocks(bbcode) {
        let prefix = match block.kind {
            Kind::Rule => continue,
            Kind::Item { .. } => "• ",
            _ => "",
        };
        let content = block.text();
        let content = content.trim();
        if !content.is_empty() {
            if !plain.is_empty() {
                plain.push('\n');
            }
            plain.push_str(prefix);
            plain.push_str(content);
        }
    }
    plain
}

pub(super) fn preview(plain: &str) -> Option<&str> {
    let end = plain
        .char_indices()
        .nth(600)
        .map_or(plain.len(), |(at, _)| at)
        .min(
            plain
                .match_indices('\n')
                .nth(7)
                .map_or(plain.len(), |(at, _)| at),
        );
    (end < plain.len()).then(|| plain[..end].trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_labels_and_bullets_and_omits_images() {
        assert_eq!(
            plain_text(
                "[h1]A title[/h1]\r\n[b]Text[/b] [url=https://example.invalid]Link[/url]\n\
                 [img]https://example.invalid/image.png[/img]\n[list][*]First[*][i]Second[/i][/list]"
            ),
            "A title\nText Link\n• First\n• Second"
        );
        assert_eq!(
            plain_text("Keep [literal] brackets."),
            "Keep [literal] brackets."
        );
    }

    #[test]
    fn preview_ends_at_a_character_boundary_or_after_eight_lines() {
        assert_eq!(preview(&"é".repeat(601)).unwrap().chars().count(), 600);
        let lines = ["abc"; 9].join("\n");
        assert_eq!(preview(&lines).unwrap().lines().count(), 8);
        assert_eq!(preview("Short"), None);
    }
}
