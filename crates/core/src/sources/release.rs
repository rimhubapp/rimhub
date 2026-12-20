use crate::base::error::Error;
pub use crate::base::versions::newer;
use crate::base::versions::numbers;

const REPO: &str = "https://api.github.com/repos/Mx772/RimStack/releases";
const NIGHTLY_TAG: &str = "beta";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Release {
    /// Stable: without the tag's leading `v`. Beta: `beta` and the short commit.
    pub version: String,
    pub page: String,
    pub notes: String,
}

/// The program that is running: its commit, and when that commit was made (Unix seconds).
/// Without a commit, a nightly is never offered.
#[derive(Debug, Clone, Copy)]
pub struct Running<'a> {
    pub commit: &'a str,
    pub made: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Stable,
    Nightly,
}

/// The highest numbered release that is neither a draft nor a prerelease. A tag that is
/// not a number, such as the rolling `beta`, is never one.
pub fn stable_from(json: &str) -> Option<Release> {
    let all: serde_json::Value = serde_json::from_str(json).ok()?;
    let mut best: Option<(Vec<u64>, Release)> = None;
    for item in all.as_array()? {
        let flagged = |key| item[key].as_bool().unwrap_or(false);
        let tag = item["tag_name"].as_str().unwrap_or_default();
        let version = tag.trim_start_matches('v');
        if flagged("draft")
            || flagged("prerelease")
            || !version.starts_with(|c: char| c.is_ascii_digit())
        {
            continue;
        }
        let Some(page) = item["html_url"].as_str() else {
            continue;
        };
        let numbers = numbers(version);
        if best.as_ref().is_none_or(|(held, _)| numbers > *held) {
            best = Some((
                numbers,
                Release {
                    version: version.to_string(),
                    page: page.to_string(),
                    notes: item["body"].as_str().unwrap_or_default().to_string(),
                },
            ));
        }
    }
    best.map(|(_, release)| release)
}

/// The rolling release's notes say `Built at <commit> on <YYYY-MM-DD HH:MM> UTC.` and, for
/// each system, `- <system>: built from <commit>` (written by `packaging/release.sh`).
/// The system's own line wins: a system whose build failed keeps its older files.
pub fn nightly_from(json: &str, system: &str, running: Running) -> Option<Release> {
    let answer: serde_json::Value = serde_json::from_str(json).ok()?;
    let (release, commit, made) = beta_release(&answer, system)?;
    (made >= running.made && !running.commit.is_empty() && !same_commit(commit, running.commit))
        .then_some(release)
}

fn same_commit(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && (a.starts_with(b) || b.starts_with(a))
}

fn beta_release<'a>(
    answer: &'a serde_json::Value,
    system: &str,
) -> Option<(Release, &'a str, i64)> {
    let notes = answer["body"].as_str()?;
    let (changes, header) = notes.split_once("Built at ")?;
    let (commit, made) = header.split_once(" on ")?;
    let made = unix_seconds(made.get(..16)?)?;
    let system_prefix = format!("- {system}: ");
    let commit = match notes
        .lines()
        .find_map(|line| line.strip_prefix(&system_prefix))
    {
        Some(line) => line
            .strip_prefix("built from ")?
            .split_whitespace()
            .next()?
            .trim_end_matches(','),
        None => commit.trim(),
    };
    if commit.len() < 7 || !commit.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some((
        Release {
            version: format!("beta {}", &commit[..7]),
            page: answer["html_url"].as_str()?.to_owned(),
            notes: changes.trim().to_owned(),
        },
        commit,
        made,
    ))
}

/// `YYYY-MM-DD HH:MM`, read as UTC.
pub fn unix_seconds(text: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute) = (number(11..13)?, number(14..16)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let of_year = year.rem_euclid(400);
    let of_month = (month + 9) % 12;
    let of_day = (153 * of_month + 2) / 5 + day - 1;
    let of_era = of_year * 365 + of_year / 4 - of_year / 100 + of_day;
    let days = era * 146_097 + of_era - 719_468;
    Some(days * 86_400 + hour * 3_600 + minute * 60)
}

/// None where nothing newer is published. Blocks on the network.
pub fn check(channel: Channel, system: &str, running: Running) -> Result<Option<Release>, Error> {
    let url = match channel {
        Channel::Stable => format!("{REPO}?per_page=30"),
        Channel::Nightly => format!("{REPO}/tags/{NIGHTLY_TAG}"),
    };
    let Some(body) = fetch(&url)? else {
        return Ok(None);
    };
    Ok(match channel {
        Channel::Stable => stable_from(&body),
        Channel::Nightly => nightly_from(&body, system, running),
    })
}

/// Release notes for the exact installed build, when it is still published.
pub fn installed(
    version: &str,
    beta: bool,
    system: &str,
    commit: &str,
) -> Result<Option<Release>, Error> {
    let tag = if beta {
        NIGHTLY_TAG.to_owned()
    } else {
        format!("v{version}")
    };
    let Some(body) = fetch(&format!("{REPO}/tags/{tag}"))? else {
        return Ok(None);
    };
    let Ok(answer) = serde_json::from_str::<serde_json::Value>(&body) else {
        return Ok(None);
    };
    if beta {
        return Ok(beta_release(&answer, system)
            .filter(|(_, built, _)| same_commit(built, commit))
            .map(|(release, _, _)| release));
    }
    Ok(answer["html_url"].as_str().map(|page| Release {
        version: version.to_owned(),
        page: page.to_owned(),
        notes: answer["body"].as_str().unwrap_or_default().to_owned(),
    }))
}

fn fetch(url: &str) -> Result<Option<String>, Error> {
    let asked = crate::base::web::agent(crate::base::web::ANSWER)
        .get(url)
        .header("User-Agent", "RimStack")
        .header("Accept", "application/vnd.github+json")
        .call();
    match asked {
        Ok(mut answer) => answer
            .body_mut()
            .read_to_string()
            .map(Some)
            .map_err(crate::base::web::failed),
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(problem) => Err(crate::base::web::failed(problem)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTES: &str = "Changes since v0.9.10:\n\n- Better mod review\n\nBuilt at e963c8a on 2026-10-15 01:09 UTC.\n\n- linux: built from e963c8a\n- windows: built from 1111111, not rebuilt from e963c8a (its build failed)\n- macos: built from e963c8a\n";

    fn nightly(notes: &str) -> String {
        serde_json::json!({ "body": notes, "html_url": "https://github.com/o/r/releases/tag/beta" })
            .to_string()
    }

    fn running(commit: &str, made: &str) -> Running<'static> {
        Running {
            commit: Box::leak(commit.to_string().into_boxed_str()),
            made: unix_seconds(made).unwrap(),
        }
    }

    #[test]
    fn stable_is_the_highest_number_that_is_not_a_draft_a_prerelease_or_the_rolling_beta() {
        let list = r#"[
            {"tag_name":"beta","prerelease":true,"html_url":"https://x/beta"},
            {"tag_name":"v0.10.0-beta.1","prerelease":true,"html_url":"https://x/b1"},
            {"tag_name":"v0.9.3","html_url":"https://x/093"},
            {"tag_name":"v0.9.10","html_url":"https://x/0910","body":"Stable changes"},
            {"tag_name":"v1.0.0","draft":true,"html_url":"https://x/draft"}
        ]"#;
        let found = stable_from(list).unwrap();
        assert_eq!(
            (found.version.as_str(), found.page.as_str()),
            ("0.9.10", "https://x/0910")
        );
        assert_eq!(found.notes, "Stable changes");
        let only_beta = r#"[{"tag_name":"beta","prerelease":true,"html_url":"https://x/beta"}]"#;
        assert_eq!(stable_from(only_beta), None);
        assert_eq!(stable_from(r#"{"message":"Not Found"}"#), None);
    }

    #[test]
    fn a_nightly_is_newer_when_its_commit_differs_and_was_built_after_this_one() {
        let json = nightly(NOTES);
        let older = running("a1b2c3d", "2026-10-14 12:00");
        let found = nightly_from(&json, "linux", older).unwrap();
        assert_eq!(found.version, "beta e963c8a");
        assert!(found.notes.contains("Better mod review"));
        assert!(!found.notes.contains("Built at"));
        assert_eq!(
            nightly_from(&json, "linux", running("e963c8a1234", "2026-10-14 12:00")),
            None
        );
        assert_eq!(
            nightly_from(&json, "linux", running("a1b2c3d", "2026-10-16 09:00")),
            None
        );
        assert_eq!(
            nightly_from(&json, "linux", running("", "2026-10-14 12:00")),
            None
        );
    }

    #[test]
    fn a_nightly_is_read_for_the_system_that_asks() {
        let json = nightly(NOTES);
        let older = running("a1b2c3d", "2026-10-14 12:00");
        assert_eq!(
            nightly_from(&json, "windows", older).unwrap().version,
            "beta 1111111"
        );
        assert_eq!(
            nightly_from(&json, "freebsd", older).unwrap().version,
            "beta e963c8a"
        );
        assert_eq!(nightly_from(&nightly("nothing here"), "linux", older), None);
        assert_eq!(nightly_from("not json", "linux", older), None);
    }

    #[test]
    fn a_date_reads_as_unix_seconds() {
        assert_eq!(unix_seconds("1970-01-01 00:00"), Some(0));
        assert_eq!(unix_seconds("2026-10-15 01:09"), Some(1_792_026_540));
        assert_eq!(unix_seconds("2026-13-15 01:09"), None);
    }
}
