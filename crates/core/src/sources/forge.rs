//! Releases on Git hosts: which repository a link names, the request that lists its releases,
//! and what the answer says. Nothing here reads a file or opens a connection, so the caller
//! decides when and how often to ask. GitHub, GitLab.com and Codeberg (Gitea's API) are known;
//! any other host is skipped rather than guessed at.

use serde_json::Value;

/// The API shape a host speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    GitHub,
    GitLab,
    /// Codeberg runs Forgejo, which keeps Gitea's API.
    Gitea,
}

/// A repository on a host that is known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repo {
    pub kind: Kind,
    /// Lower-case, without `www.`.
    pub host: String,
    /// GitLab's may be a group path (`group/sub`).
    pub owner: String,
    pub repo: String,
}

/// The kind of API a host speaks, for the hosts RimHub knows.
pub fn kind_of(host: &str) -> Option<Kind> {
    match host {
        "github.com" => Some(Kind::GitHub),
        "gitlab.com" => Some(Kind::GitLab),
        "codeberg.org" => Some(Kind::Gitea),
        _ => None,
    }
}

impl Repo {
    /// The repository a web or clone link names: `https://host/owner/repo` with anything after
    /// it ignored, or `git@host:owner/repo.git`. Credentials in a link are dropped, never kept.
    pub fn from_url(url: &str) -> Option<Self> {
        let url = url.trim();
        let (host, path) = if let Some(rest) = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
        {
            let (authority, path) = rest.split_once('/')?;
            let host = authority.rsplit('@').next()?;
            (host.split(':').next()?, path)
        } else {
            url.strip_prefix("git@")?.split_once(':')?
        };
        let host = host.to_ascii_lowercase();
        let host = host.strip_prefix("www.").unwrap_or(&host);
        let kind = kind_of(host)?;
        let path = path.split(['?', '#']).next().unwrap_or_default();
        let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        if kind == Kind::GitLab {
            if let Some(at) = parts.iter().position(|p| *p == "-") {
                parts.truncate(at);
            }
        } else {
            parts.truncate(2);
        }
        let last = parts.pop()?;
        let repo = last.strip_suffix(".git").unwrap_or(last);
        let owner = parts.join("/");
        let clean = |s: &str| {
            !s.is_empty()
                && s.split('/').all(|p| {
                    !p.is_empty()
                        && p != ".."
                        && p.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                })
        };
        (clean(&owner) && clean(repo)).then(|| Self {
            kind,
            host: host.to_owned(),
            owner,
            repo: repo.to_owned(),
        })
    }

    /// `host/owner/repo`, lower-case: what ids and caches are keyed by.
    pub fn key(&self) -> String {
        format!("{}/{}/{}", self.host, self.owner, self.repo).to_ascii_lowercase()
    }

    pub fn page(&self) -> String {
        format!("https://{}/{}/{}", self.host, self.owner, self.repo)
    }

    /// The request that lists the newest five releases.
    pub fn request(&self) -> String {
        match self.kind {
            Kind::GitHub => format!(
                "https://api.github.com/repos/{}/{}/releases?per_page=5",
                self.owner, self.repo
            ),
            Kind::GitLab => format!(
                "https://{}/api/v4/projects/{}/releases?per_page=5",
                self.host,
                escape(&format!("{}/{}", self.owner, self.repo), false)
            ),
            Kind::Gitea => format!(
                "https://{}/api/v1/repos/{}/{}/releases?limit=5",
                self.host, self.owner, self.repo
            ),
        }
    }

    /// The page of one release.
    pub fn release_page(&self, tag: &str) -> String {
        match self.kind {
            Kind::GitLab => format!("{}/-/releases/{}", self.page(), escape(tag, false)),
            _ => format!("{}/releases/tag/{}", self.page(), escape(tag, true)),
        }
    }
}

/// Percent-encodes everything but unreserved characters (and `/`, where a path keeps it).
fn escape(text: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) || (keep_slash && b == b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// One release, as the host lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    /// Empty when the host has none.
    pub name: String,
    /// Seconds since 1970.
    pub time: u64,
    /// Plain text, at most `BODY_MOST` bytes.
    pub body: String,
}

/// What a release's body may weigh.
pub const BODY_MOST: usize = 8 * 1024;

/// The releases in a host's answer, in its order. Drafts are left out. An answer that is not a
/// list of releases gives none.
pub fn parse(kind: Kind, json: &str) -> Vec<Release> {
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let (times, words): (&[&str], &str) = match kind {
        Kind::GitLab => (&["released_at", "created_at"], "description"),
        _ => (&["published_at", "created_at"], "body"),
    };
    list.iter()
        .take(20)
        .filter_map(|r| {
            let text = |key: &str| r.get(key).and_then(Value::as_str);
            let tag = text("tag_name").filter(|t| !t.is_empty() && t.len() <= 128)?;
            if r.get("draft").and_then(Value::as_bool) == Some(true) {
                return None;
            }
            Some(Release {
                tag: tag.to_owned(),
                name: text("name").unwrap_or_default().trim().to_owned(),
                time: times.iter().find_map(|k| text(k).and_then(seconds))?,
                body: plain(text(words).unwrap_or_default(), BODY_MOST),
            })
        })
        .collect()
}

fn seconds(stamp: &str) -> Option<u64> {
    let at = stamp.parse::<jiff::Timestamp>().ok()?.as_second();
    u64::try_from(at).ok()
}

/// What a host said about how much it will answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rate {
    /// Requests left in the window.
    pub remaining: Option<u64>,
    /// When the window ends, in seconds since 1970.
    pub reset: Option<u64>,
    /// Seconds to wait, from `Retry-After`.
    pub retry_after: Option<u64>,
}

/// Reads the rate headers: `X-RateLimit-Remaining` / `-Reset` (GitHub, Gitea) or
/// `RateLimit-Remaining` / `-Reset` (GitLab). `header` is given a lower-case name.
pub fn rate(kind: Kind, header: impl Fn(&str) -> Option<String>) -> Rate {
    let number = |name: &str| header(name).and_then(|v| v.trim().parse::<u64>().ok());
    let (remaining, reset) = match kind {
        Kind::GitLab => ("ratelimit-remaining", "ratelimit-reset"),
        _ => ("x-ratelimit-remaining", "x-ratelimit-reset"),
    };
    Rate {
        remaining: number(remaining),
        reset: number(reset),
        retry_after: number("retry-after"),
    }
}

/// Markdown (and the HTML it carries) as plain lines, cut to `most` bytes. Links keep their
/// words, pictures and tags go, headings and list marks lose their symbols or become `-`.
pub fn plain(markdown: &str, most: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut in_html_comment = false;
    for raw in markdown.replace("\r\n", "\n").lines() {
        let mut line = raw.trim().to_owned();
        if in_html_comment {
            if let Some(end) = line.find("-->") {
                in_html_comment = false;
                line = line[end + 3..].trim().to_owned();
            } else {
                continue;
            }
        }
        while let Some(start) = line.find("<!--") {
            match line[start..].find("-->") {
                Some(end) => line.replace_range(start..start + end + 3, ""),
                None => {
                    line.truncate(start);
                    in_html_comment = true;
                }
            }
        }
        let line = line.trim();
        if line.is_empty() && !raw.trim().is_empty() {
            continue;
        }
        if line.starts_with("```") || line.starts_with("~~~") {
            continue;
        }
        let rule = line
            .chars()
            .all(|c| matches!(c, '-' | '*' | '_' | '=' | ' '));
        if rule && line.chars().filter(|c| *c != ' ').count() >= 3 {
            continue;
        }
        let mut line = line.trim_start_matches('>').trim_start().to_owned();
        if line.starts_with('#') {
            line = line.trim_start_matches('#').trim().to_owned();
        } else if let Some(item) = ["- ", "* ", "+ "]
            .iter()
            .find_map(|mark| line.strip_prefix(mark))
        {
            line = format!("- {}", item.trim_start());
        }
        let line = inline(&line).trim().to_owned();
        if line.is_empty() && lines.last().is_none_or(String::is_empty) {
            continue;
        }
        lines.push(line);
    }
    let mut text = lines.join("\n").trim().to_owned();
    if text.len() > most {
        text.truncate(text.floor_char_boundary(most));
    }
    text
}

/// One line without its inline marks.
fn inline(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        match c {
            '!' if chars.get(at + 1) == Some(&'[') => {
                if let Some((_, after)) = link_at(&chars, at + 1) {
                    at = after;
                    continue;
                }
            }
            '[' => {
                if let Some((words, after)) = link_at(&chars, at) {
                    out.push_str(&inline(&words));
                    at = after;
                    continue;
                }
            }
            '<' if chars
                .get(at + 1)
                .is_some_and(|n| n.is_ascii_alphabetic() || *n == '/')
                && let Some(end) = chars[at..].iter().position(|c| *c == '>') =>
            {
                let inside: String = chars[at + 1..at + end].iter().collect();
                // An address in angle brackets is a link written out; anything else is a tag.
                if inside.starts_with("http://") || inside.starts_with("https://") {
                    out.push_str(&inside);
                }
                at += end + 1;
                continue;
            }
            '*' | '`' => {
                at += 1;
                continue;
            }
            '~' | '_' if chars.get(at + 1) == Some(&c) => {
                at += 2;
                continue;
            }
            _ => {}
        }
        out.push(c);
        at += 1;
    }
    out
}

/// `[words](address)` starting at `at`: the words and where the text goes on.
fn link_at(chars: &[char], at: usize) -> Option<(String, usize)> {
    let mut depth = 0;
    let mut close = None;
    for (i, c) in chars.iter().enumerate().skip(at) {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    if chars.get(close + 1) != Some(&'(') {
        return None;
    }
    let end = chars[close..].iter().position(|c| *c == ')')? + close;
    Some((chars[at + 1..close].iter().collect(), end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_name_a_repository_on_a_known_host_only() {
        let repo = |url| Repo::from_url(url).map(|r| (r.kind, r.key(), r.request()));
        assert_eq!(
            repo("https://github.com/Example/Tools.git"),
            Some((
                Kind::GitHub,
                "github.com/example/tools".into(),
                "https://api.github.com/repos/Example/Tools/releases?per_page=5".into()
            ))
        );
        assert_eq!(
            repo("git@github.com:example/tools.git").map(|r| r.1),
            Some("github.com/example/tools".into())
        );
        assert_eq!(
            repo("https://www.github.com/example/tools/tree/main/Source").map(|r| r.1),
            Some("github.com/example/tools".into())
        );
        assert_eq!(
            repo("https://gitlab.com/example/tools").map(|r| r.2),
            Some("https://gitlab.com/api/v4/projects/example%2Ftools/releases?per_page=5".into())
        );
        assert_eq!(
            repo("https://gitlab.com/group/sub/tools/-/issues").map(|r| r.2),
            Some(
                "https://gitlab.com/api/v4/projects/group%2Fsub%2Ftools/releases?per_page=5".into()
            )
        );
        assert_eq!(
            repo("https://codeberg.org/example/tools").map(|r| r.2),
            Some("https://codeberg.org/api/v1/repos/example/tools/releases?limit=5".into())
        );
        assert_eq!(repo("https://git.example.invalid/example/tools"), None);
        assert_eq!(repo("https://github.com/example"), None);
        assert_eq!(repo("https://github.com/exa mple/tools"), None);
        assert_eq!(repo("https://github.com/../tools"), None);
        // A token in a link is never kept.
        let with_token = Repo::from_url("https://user:secret@github.com/example/tools").unwrap();
        assert_eq!(with_token.page(), "https://github.com/example/tools");
    }

    #[test]
    fn a_release_has_a_page_on_each_host() {
        let page = |url: &str, tag| Repo::from_url(url).unwrap().release_page(tag);
        assert_eq!(
            page("https://github.com/e/t", "v1.2"),
            "https://github.com/e/t/releases/tag/v1.2"
        );
        assert_eq!(
            page("https://gitlab.com/e/t", "v1/2 x"),
            "https://gitlab.com/e/t/-/releases/v1%2F2%20x"
        );
        assert_eq!(
            page("https://codeberg.org/e/t", "v1"),
            "https://codeberg.org/e/t/releases/tag/v1"
        );
    }

    const GITHUB: &str = r###"[
        {"tag_name":"v2.0","name":"Winter","published_at":"2024-02-03T04:05:06Z","draft":false,"prerelease":false,
         "body":"## Changes\r\n- **Fixed** the [tooltip](https://example.invalid/t)\r\n- Added `Korean`\r\n"},
        {"tag_name":"v2.1-draft","name":"Hidden","published_at":"2024-03-01T00:00:00Z","draft":true,"body":"no"},
        {"tag_name":"v1.0","name":null,"created_at":"2023-01-01T00:00:00Z","body":null}
    ]"###;

    #[test]
    fn github_releases_parse_and_leave_out_drafts() {
        let list = parse(Kind::GitHub, GITHUB);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].tag, "v2.0");
        assert_eq!(list[0].name, "Winter");
        assert_eq!(list[0].time, 1_706_933_106);
        assert_eq!(list[0].body, "Changes\n- Fixed the tooltip\n- Added Korean");
        assert_eq!((list[1].tag.as_str(), list[1].name.as_str()), ("v1.0", ""));
        assert_eq!((list[1].time, list[1].body.as_str()), (1_672_531_200, ""));
    }

    #[test]
    fn gitlab_and_gitea_releases_parse() {
        let gitlab = r#"[{"tag_name":"v3","name":"Three","description":"Hello\n\nWorld",
            "created_at":"2024-01-01T00:00:00.123Z","released_at":"2024-01-02T00:00:00.000+01:00"}]"#;
        let list = parse(Kind::GitLab, gitlab);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].time, 1_704_150_000);
        assert_eq!(list[0].body, "Hello\n\nWorld");
        let gitea = r#"[{"tag_name":"v4","name":"Four","body":"Notes","draft":false,
            "published_at":"2024-01-01T00:00:00+00:00","html_url":"https://codeberg.org/e/t/releases/tag/v4"}]"#;
        let list = parse(Kind::Gitea, gitea);
        assert_eq!(
            (list[0].tag.as_str(), list[0].time, list[0].body.as_str()),
            ("v4", 1_704_067_200, "Notes")
        );
    }

    #[test]
    fn an_answer_that_is_not_a_list_of_releases_gives_none() {
        for json in [
            "",
            "{}",
            r#"{"message":"rate limit"}"#,
            "[1,2]",
            r#"[{"x":1}]"#,
        ] {
            assert!(parse(Kind::GitHub, json).is_empty(), "{json}");
        }
    }

    #[test]
    fn rate_headers_are_read_by_the_hosts_names() {
        let github = |name: &str| {
            [
                ("x-ratelimit-remaining", "0"),
                ("x-ratelimit-reset", "1700000000"),
            ]
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| (*v).to_owned())
        };
        assert_eq!(
            rate(Kind::GitHub, github),
            Rate {
                remaining: Some(0),
                reset: Some(1_700_000_000),
                retry_after: None
            }
        );
        let gitlab = |name: &str| match name {
            "ratelimit-remaining" => Some(" 7 ".to_owned()),
            "retry-after" => Some("30".to_owned()),
            _ => None,
        };
        assert_eq!(
            rate(Kind::GitLab, gitlab),
            Rate {
                remaining: Some(7),
                reset: None,
                retry_after: Some(30)
            }
        );
        assert_eq!(rate(Kind::GitLab, github), Rate::default());
    }

    #[test]
    fn markdown_becomes_plain_lines_within_the_bound() {
        let text = "# Title\n\n\n\n> quoted **bold** _kept_ snake_case\n![pic](https://x.invalid/a.png) text\n<!-- hidden\nstill -->\n<b>tag</b> <https://example.invalid>\n---\n* one\n+ two\n```\ncode\n```";
        assert_eq!(
            plain(text, BODY_MOST),
            "Title\n\nquoted bold _kept_ snake_case\ntext\ntag https://example.invalid\n- one\n- two\ncode"
        );
        let long = "é".repeat(BODY_MOST);
        let cut = plain(&long, BODY_MOST);
        assert!(cut.len() <= BODY_MOST && cut.chars().all(|c| c == 'é'));
    }
}
