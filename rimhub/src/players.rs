//! What other players say works: the aggregate file (works-on.md sections 7 and 8).
//!
//! Schema 2 of `GET <reports_url>/v1/aggregates/<game>` carries dated overall, recent and
//! per-mod-version counts. Parsing checks the schema and caps and can retain only installed mods.
//!
//! **Kept** as `<data>/RimHub/reports-<game>.json.gz`: the gzip bytes the server sent, with the
//! ETag it gave them in the gzip header's comment, so the two can never part. A fetch sends
//! `If-None-Match` with that ETag; a `304` keeps the file (its time is touched, so "checked
//! within 6 h" survives a restart). A file that doesn't read never replaces a good kept one.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::language::tr;
use crate::tr;

/// `schema` in the aggregate file.
pub const SCHEMA: u32 = 2;
/// The threshold when the file doesn't say (works-on.md section 7: the file's value rules).
pub const MIN_ANSWERS: u32 = 3;
/// The server retains at most this many version buckets per mod and game.
pub const MAX_VERSIONS: usize = 5;
/// A file bigger than this (as sent, and as unpacked) is refused.
pub const MAX_BYTES: u64 = 32 * 1024 * 1024;
/// The aggregate is fetched on its own at most this often (seconds); asking fetches at once.
pub const REFRESH_SECS: u64 = 6 * 60 * 60;

/// What players said about one mod on one game version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Figure {
    /// Worked.
    pub yes: u32,
    /// Worked + Didn't work ("don't know" counts nowhere).
    pub total: u32,
}

impl Figure {
    /// The share shown, in whole percent.
    pub fn percent(self) -> u32 {
        if self.total == 0 {
            return 0;
        }
        let share = (u64::from(self.yes) * 100 + u64::from(self.total) / 2) / u64::from(self.total);
        share.min(100) as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis<'a> {
    Version(&'a str),
    Recent(u32),
    Overall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selected<'a> {
    pub figure: Figure,
    pub basis: Basis<'a>,
    pub date: chrono::NaiveDate,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Figures {
    overall: Dated,
    // Require the field while allowing null when nobody answered in the window.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    recent: Option<Dated>,
    versions: HashMap<String, Dated>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
struct Dated(u32, u32, chrono::NaiveDate);

impl Dated {
    fn select<'a>(self, basis: Basis<'a>, min: u32) -> Option<Selected<'a>> {
        let Self(yes, total, date) = self;
        (total >= min).then_some(Selected {
            figure: Figure { yes, total },
            basis,
            date,
        })
    }
}

/// A parsed aggregate: what players say about the mods asked for.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Aggregate {
    pub game: String,
    pub generated: Option<String>,
    /// Authoritative for display: a mod with fewer answers shows no figure.
    pub min_answers: u32,
    pub recent_days: u32,
    /// By `rule_key` (folded package ID).
    figures: HashMap<String, Figures>,
}

impl Aggregate {
    /// Prefer the installed version, then recent answers, then all answers.
    pub fn figure(&self, key: &str, version: &str) -> Option<Selected<'_>> {
        let figures = self.figures.get(key)?;
        let min = self.min_answers.max(1);
        crate::reports::clean_version(version)
            .and_then(|v| figures.versions.get_key_value(&v))
            .and_then(|(v, f)| f.select(Basis::Version(v), min))
            .or_else(|| figures.recent?.select(Basis::Recent(self.recent_days), min))
            .or_else(|| figures.overall.select(Basis::Overall, min))
    }

    pub fn len(&self) -> usize {
        self.figures.len()
    }

    pub fn is_empty(&self) -> bool {
        self.figures.is_empty()
    }
}

#[derive(Deserialize)]
struct Header {
    schema: u64,
}

#[derive(Deserialize)]
struct Raw {
    game: String,
    #[serde(default)]
    generated: Option<String>,
    #[serde(default)]
    min_answers: Option<u32>,
    recent_days: u32,
    mods: HashMap<String, Figures>,
}

/// Reads an aggregate for `game`. `keep`: the mods worth holding (installed ones); `None` keeps
/// all. Mods under the file's `min_answers` (or `MIN_ANSWERS` when it has none) are dropped.
pub fn parse(
    bytes: &[u8],
    game: &str,
    keep: Option<&HashSet<String>>,
) -> Result<Aggregate, String> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(tr("The player answers file is too big to read").into());
    }
    let garbled = || tr("The player answers file isn't one RimHub can read");
    let header: Header = serde_json::from_slice(bytes).map_err(|_| garbled())?;
    if header.schema != u64::from(SCHEMA) {
        let message = if header.schema > u64::from(SCHEMA) {
            tr("The player answers file is from a newer version of RimHub's server")
        } else {
            garbled()
        };
        return Err(message.into());
    }
    let raw: Raw = serde_json::from_slice(bytes).map_err(|_| garbled())?;
    if raw.game != game {
        return Err(tr!(
            "The player answers are for RimWorld {}, not {}",
            raw.game,
            game
        ));
    }
    if raw.recent_days == 0 {
        return Err(garbled().into());
    }
    let min_answers = raw.min_answers.unwrap_or(MIN_ANSWERS).max(1);
    let mut figures = HashMap::new();
    for (id, entry) in raw.mods {
        let overall = entry.overall;
        let valid_subset = |f: &Dated| {
            f.0 <= f.1
                && f.1 > 0
                && f.0 <= overall.0
                && f.1 <= overall.1
                && f.1 - f.0 <= overall.1 - overall.0
                && f.2 <= overall.2
        };
        if overall.0 > overall.1
            || entry.recent.as_ref().is_some_and(|f| !valid_subset(f))
            || entry.versions.len() > MAX_VERSIONS
            || entry
                .versions
                .iter()
                .any(|(version, f)| !crate::reports::valid_version(version) || !valid_subset(f))
        {
            return Err(garbled().into());
        }
        if overall.1 < min_answers || keep.is_some_and(|k| !k.contains(&id)) {
            continue;
        }
        figures.insert(id, entry);
    }
    Ok(Aggregate {
        game: raw.game,
        generated: raw.generated,
        min_answers,
        recent_days: raw.recent_days,
        figures,
    })
}

/// `<dir>/reports-<game>.json.gz`.
pub fn file_in(dir: &Path, game: &str) -> PathBuf {
    let game: String = game
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.')
        .collect();
    dir.join(format!("reports-{game}.json.gz"))
}

fn gunzip(bytes: &[u8]) -> Result<(Vec<u8>, Option<String>), String> {
    let mut reader = flate2::read::GzDecoder::new(bytes);
    let mut out = Vec::new();
    // One byte over the cap says the file is too big without unpacking all of a bomb.
    (&mut reader)
        .take(MAX_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    let etag = reader
        .header()
        .and_then(|h| h.comment())
        .and_then(|c| std::str::from_utf8(c).ok())
        .filter(|c| !c.is_empty())
        .map(str::to_owned);
    Ok((out, etag))
}

/// The kept file: its aggregate and the ETag it was served with. `None` when there is none or it
/// doesn't read (it is then ignored, never repaired here).
pub fn read_kept(
    path: &Path,
    game: &str,
    keep: Option<&HashSet<String>>,
) -> Option<(Aggregate, Option<String>)> {
    let size = std::fs::metadata(path).ok()?.len();
    if size > MAX_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let (json, etag) = gunzip(&bytes).ok()?;
    Some((parse(&json, game, keep).ok()?, etag))
}

/// Keeps `gzip` (what the server sent) with its `etag`, replacing the file in one step.
fn keep_file(path: &Path, json: &[u8], etag: Option<&str>) -> Result<(), String> {
    let mut packed = Vec::new();
    let mut builder = flate2::GzBuilder::new();
    if let Some(etag) = etag {
        builder = builder.comment(etag.as_bytes());
    }
    let mut writer = builder.write(&mut packed, flate2::Compression::default());
    writer.write_all(json).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    rimstack_core::base::atomic_file::write(path, packed).map_err(|e| e.to_string())
}

/// Marks the kept file as checked just now.
fn touch(path: &Path) {
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

/// What a fetch found.
#[derive(Debug)]
pub enum Reply {
    /// A new file, parsed (and kept when there was a place to keep it).
    Fresh(Aggregate),
    /// The server said nothing changed (`304`): the kept file's aggregate.
    Same(Aggregate),
}

/// The address of a game's aggregate under the server `base`.
pub fn url(base: &str, game: &str) -> String {
    format!(
        "{}/v1/aggregates/{}",
        base.trim().trim_end_matches('/'),
        game
    )
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into()
}

/// Fetches `game`'s aggregate from `base`. `to`: where it is kept (and where the ETag to send
/// comes from). Runs on a thread: it blocks on the network and the disk.
pub fn fetch(
    base: &str,
    game: &str,
    to: Option<&Path>,
    keep: Option<&HashSet<String>>,
) -> Result<Reply, String> {
    if base.trim().is_empty() {
        return Err(
            tr("No reports server is set. Add its address in Settings, Community data").into(),
        );
    }
    // Only a kept file that reads says its ETag: a bad one is fetched over.
    let kept = to.and_then(|p| read_kept(p, game, keep));
    let mut request = agent()
        .get(url(base, game))
        .header("Accept-Encoding", "gzip");
    if let Some(etag) = kept.as_ref().and_then(|(_, e)| e.as_deref()) {
        request = request.header("If-None-Match", etag);
    }
    let mut response = request
        .call()
        .map_err(|_| tr!("no connection to {}", base.trim()))?;
    let status = response.status().as_u16();
    match status {
        304 => match kept {
            Some((aggregate, _)) => {
                if let Some(to) = to {
                    touch(to);
                }
                Ok(Reply::Same(aggregate))
            }
            None => Err(tr("The server said nothing changed, but nothing is kept").into()),
        },
        200 => {
            let etag = response
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            // `ureq` unpacks gzip, so this is the JSON, and it is capped as unpacked.
            let json = response
                .body_mut()
                .with_config()
                .limit(MAX_BYTES + 1)
                .read_to_vec()
                .map_err(|_| tr("The player answers file is too big to read").to_string())?;
            let aggregate = parse(&json, game, keep)?;
            if let Some(to) = to {
                // A file that can't be kept still shows this run.
                let _ = keep_file(to, &json, etag.as_deref());
            }
            Ok(Reply::Fresh(aggregate))
        }
        other => Err(tr!("the server answered {}", other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    const GOOD: &str = include_str!("../tests/fixtures/reports/aggregate-1.6.json");

    fn keys(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_golden_aggregate_parses_and_its_figures_are_the_servers() {
        let a = parse(GOOD.as_bytes(), "1.6", None).unwrap();
        assert_eq!((a.min_answers, a.recent_days), (3, 90));
        assert_eq!(a.generated.as_deref(), Some("2026-12-10T14:03:00Z"));
        let selected = a.figure("madeup.roads", "2.3").unwrap();
        assert_eq!(selected.figure, Figure { yes: 10, total: 12 });
        assert_eq!(selected.basis, Basis::Version("2.3"));
        assert_eq!(selected.date.to_string(), "2026-12-03");
        assert_eq!(a.len(), 5);
    }

    #[test]
    fn only_installed_mods_are_held() {
        let a = parse(GOOD.as_bytes(), "1.6", Some(&keys(&["madeup.roads"]))).unwrap();
        assert_eq!(a.len(), 1);
        assert!(a.figure("madeup.roads", "").is_some());
    }

    #[test]
    fn the_files_threshold_beats_the_constant() {
        let mut file: serde_json::Value = serde_json::from_str(GOOD).unwrap();
        file["min_answers"] = 13.into();
        let parsed =
            |file: &serde_json::Value| parse(file.to_string().as_bytes(), "1.6", None).unwrap();
        let higher = parsed(&file);
        assert_eq!((higher.len(), higher.min_answers), (3, 13));
        assert_eq!(
            higher.figure("madeup.roads", "2.3").unwrap().basis,
            Basis::Recent(90)
        );
        assert_eq!(higher.figure("madeup.murals", "1.4"), None);
        file.as_object_mut().unwrap().remove("min_answers");
        assert_eq!(parsed(&file).min_answers, MIN_ANSWERS);
    }

    #[test]
    fn garbled_unknown_and_oversized_files_are_refused() {
        for (bytes, why) in [
            (&b"not json"[..], "isn't one"),
            (br#"{"schema":2,"game":"1.6"}"#, "isn't one"),
            (
                br#"{"schema":1,"game":"1.6","mods":{"madeup.roads":[5,7]}}"#,
                "isn't one",
            ),
            (
                br#"{"schema":2,"game":"1.6","recent_days":90,"mods":{"madeup.roads":"x"}}"#,
                "isn't one",
            ),
            (br#"{"game":"1.6","mods":{}}"#, "isn't one"),
            (br#"{"schema":3,"game":"1.6","mods":{}}"#, "newer version"),
            (
                br#"{"schema":2,"game":"1.7","recent_days":90,"mods":{}}"#,
                "not 1.6",
            ),
        ] {
            let err = parse(bytes, "1.6", None).unwrap_err();
            assert!(err.contains(why), "{err}");
        }
        let big = vec![b' '; MAX_BYTES as usize + 1];
        assert!(parse(&big, "1.6", None).unwrap_err().contains("too big"));
    }

    #[test]
    fn invalid_buckets_and_oversized_version_maps_are_refused() {
        use serde_json::json;
        let golden: serde_json::Value = serde_json::from_str(GOOD).unwrap();
        for (field, invalid) in [
            ("overall", json!([5, 2, "2026-12-03"])),
            ("recent", json!([2, 3, "2026-02-30"])),
            ("recent", json!([11, 12, "2026-12-03"])),
            ("versions", json!({" ": [1, 2, "2026-12-03"]})),
            ("versions", json!({"2.3": [1, 2, "2026-12-06"]})),
            (
                "versions",
                json!({"1": [1, 2, "2026-10-03"], "2": [1, 2, "2026-10-03"],
                "3": [1, 2, "2026-10-03"], "4": [1, 2, "2026-10-03"],
                "5": [1, 2, "2026-10-03"], "6": [1, 2, "2026-10-03"]}),
            ),
        ] {
            let mut file = golden.clone();
            file["mods"]["madeup.roads"][field] = invalid;
            assert!(
                parse(file.to_string().as_bytes(), "1.6", None).is_err(),
                "{file}"
            );
        }
    }

    fn gzip(text: &str) -> Vec<u8> {
        let mut packed = Vec::new();
        let mut w = flate2::GzBuilder::new().write(&mut packed, flate2::Compression::fast());
        w.write_all(text.as_bytes()).unwrap();
        w.finish().unwrap();
        packed
    }

    /// Answers each request in turn with `(status line, headers, body)`; the requests come back
    /// when the thread is joined.
    fn stub(
        replies: Vec<(&'static str, String, Vec<u8>)>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, headers, body) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut got = Vec::new();
                let mut chunk = [0u8; 4096];
                while !String::from_utf8_lossy(&got).contains("\r\n\r\n") {
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    got.extend_from_slice(&chunk[..n]);
                }
                seen.push(String::from_utf8_lossy(&got).into_owned());
                let head = format!(
                    "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
            seen
        });
        (url, thread)
    }

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rimhub-players-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_web_source_sends_gzip_and_the_etag_and_keeps_both() {
        let dir = temp("web");
        let file = file_in(&dir, "1.6");
        let ok = (
            "200 OK",
            "Content-Type: application/json\r\nContent-Encoding: gzip\r\nETag: \"abc-gzip\"\r\n"
                .to_owned(),
            gzip(GOOD),
        );
        let unchanged = (
            "304 Not Modified",
            "ETag: \"abc-gzip\"\r\n".to_owned(),
            Vec::new(),
        );
        let (base, thread) = stub(vec![ok, unchanged]);

        let Reply::Fresh(first) = fetch(&base, "1.6", Some(&file), None).unwrap() else {
            panic!("a 200 is fresh");
        };
        assert_eq!(first.len(), 5);
        // Kept with its ETag, and read back the same.
        let (kept, etag) = read_kept(&file, "1.6", None).unwrap();
        assert_eq!(
            (kept, etag.as_deref()),
            (first.clone(), Some("\"abc-gzip\""))
        );

        // The second ask carries the ETag; a 304 keeps what is stored.
        let Reply::Same(again) = fetch(&base, "1.6", Some(&file), None).unwrap() else {
            panic!("a 304 is the same");
        };
        assert_eq!(again, first);
        assert_eq!(read_kept(&file, "1.6", None).unwrap().0, first);

        let seen = thread.join().unwrap();
        let low = |i: usize| seen[i].to_lowercase();
        assert!(low(0).starts_with("get /v1/aggregates/1.6 "), "{}", seen[0]);
        assert!(low(0).contains("accept-encoding: gzip"), "{}", seen[0]);
        assert!(!low(0).contains("if-none-match"), "{}", seen[0]);
        assert!(
            low(1).contains("if-none-match: \"abc-gzip\""),
            "{}",
            seen[1]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_bad_answer_never_replaces_a_good_kept_file() {
        let dir = temp("bad");
        let file = file_in(&dir, "1.6");
        keep_file(&file, GOOD.as_bytes(), Some("\"v1\"")).unwrap();
        let before = std::fs::read(&file).unwrap();
        let replies = vec![
            ("404 Not Found", String::new(), b"{}".to_vec()),
            ("500 Internal Server Error", String::new(), b"oops".to_vec()),
            (
                "503 Service Unavailable",
                "Retry-After: 30\r\n".to_owned(),
                Vec::new(),
            ),
            ("200 OK", String::new(), b"garbled".to_vec()),
            (
                "200 OK",
                String::new(),
                br#"{"schema":9,"game":"1.6","mods":{}}"#.to_vec(),
            ),
            (
                "200 OK",
                String::new(),
                br#"{"schema":2,"game":"1.7","recent_days":90,"mods":{}}"#.to_vec(),
            ),
        ];
        let n = replies.len();
        let (base, thread) = stub(replies);
        for _ in 0..n {
            assert!(fetch(&base, "1.6", Some(&file), None).is_err());
        }
        assert_eq!(std::fs::read(&file).unwrap(), before);
        let (kept, etag) = read_kept(&file, "1.6", None).unwrap();
        assert_eq!((kept.len(), etag.as_deref()), (5, Some("\"v1\"")));
        let seen = thread.join().unwrap();
        assert_eq!(seen.len(), n);
        assert!(
            seen.iter()
                .all(|s| s.to_lowercase().contains("if-none-match"))
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unreadable_kept_file_is_fetched_over_without_an_etag() {
        let dir = temp("rot");
        let file = file_in(&dir, "1.6");
        std::fs::write(&file, b"not gzip").unwrap();
        let (base, thread) = stub(vec![(
            "200 OK",
            "ETag: \"new\"\r\n".to_owned(),
            GOOD.as_bytes().to_vec(),
        )]);
        assert!(matches!(
            fetch(&base, "1.6", Some(&file), None),
            Ok(Reply::Fresh(_))
        ));
        assert!(
            !thread.join().unwrap()[0]
                .to_lowercase()
                .contains("if-none-match")
        );
        assert_eq!(
            read_kept(&file, "1.6", None).unwrap().1.as_deref(),
            Some("\"new\"")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_oversized_answer_is_refused() {
        let (base, thread) = stub(vec![(
            "200 OK",
            String::new(),
            vec![b' '; MAX_BYTES as usize + 8],
        )]);
        assert!(
            fetch(&base, "1.6", None, None)
                .unwrap_err()
                .contains("too big")
        );
        let _ = thread.join();
    }

    #[test]
    fn no_server_is_a_sentence() {
        assert!(
            fetch("  ", "1.6", None, None)
                .unwrap_err()
                .contains("No reports server")
        );
        assert_eq!(
            url("https://x.example/ ", "1.7"),
            "https://x.example/v1/aggregates/1.7"
        );
    }
}
