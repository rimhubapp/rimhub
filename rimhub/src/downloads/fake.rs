//! A downloader that makes mods up and never touches the network or the disk: made-up mode,
//! tests and scenes use it. Its answers follow the id, so a test can ask for each outcome:
//!
//! - an id that is a multiple of 7 is a collection of five items;
//! - an id ending in `404` is unknown to Steam;
//! - an id ending in `13`, or a Git link with `broken` in it, fails to download, and Steam
//!   refuses to unsubscribe from it.

use crate::language::tr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rimstack_core::mods::demo;
use rimstack_core::mods::list::Category;

use super::{Downloader, Found, Job, Kind, Landed, Unsubscribed, Update};

const NAMES: [&str; 12] = [
    "Quiet Orchards",
    "Steel and Sawdust",
    "Tundra Trails",
    "Lanterns Expanded",
    "Pocket Workbenches",
    "Glassworks",
    "Moth Wing Apparel",
    "Ridge Runners",
    "Copper Kettles",
    "Night Market",
    "Salt Flats Biome",
    "Kind Wardens",
];

pub struct Fake {
    /// How long each step of a download takes: nothing in tests, a little in the window so the
    /// progress shows.
    pub pace: Duration,
}

impl Fake {
    pub fn instant() -> Fake {
        Fake {
            pace: Duration::ZERO,
        }
    }

    pub fn paced() -> Fake {
        Fake {
            pace: Duration::from_millis(350),
        }
    }
}

/// A made-up title that stays the same for an id.
pub fn title_of(id: &str) -> String {
    let n: u64 = id.bytes().map(u64::from).fold(7, |h, b| h * 31 + b);
    NAMES[(n % NAMES.len() as u64) as usize].to_string()
}

fn number(id: &str) -> u64 {
    id.parse().unwrap_or(1)
}

impl Downloader for Fake {
    fn look_up(&self, ids: &[String]) -> Result<Vec<Found>, String> {
        std::thread::sleep(self.pace);
        Ok(ids
            .iter()
            .filter(|id| !id.ends_with("404"))
            .map(|id| {
                let collection = number(id).is_multiple_of(7);
                Found {
                    id: id.clone(),
                    title: if collection {
                        format!("{} Collection", title_of(id))
                    } else {
                        title_of(id)
                    },
                    size: Some(number(id) % 90_000_000 + 400_000),
                    children: collection.then(|| {
                        (1..=5)
                            .map(|k| {
                                let child = format!("{}", number(id) / 10 + k * 1_000 + 1);
                                let title = title_of(&child);
                                (child, title)
                            })
                            .collect()
                    }),
                }
            })
            .collect())
    }

    fn fetch(
        &self,
        job: &Job,
        said: &(dyn Fn(Update) + Sync),
        cancel: &AtomicBool,
    ) -> Result<Landed, String> {
        let broken = match job.kind {
            Kind::Git => job.source.contains("broken"),
            _ => job.source.ends_with("13"),
        };
        for step in 1..=5 {
            std::thread::sleep(self.pace);
            if cancel.load(Ordering::Relaxed) {
                return Err(tr("Cancelled").into());
            }
            if broken && step == 3 {
                return Err(match job.kind {
                    Kind::Git => tr("git said: repository not found").into(),
                    _ => tr("SteamCMD did not download it: Timeout").into(),
                });
            }
            said(Update::Progress(Some(step as f32 / 5.0)));
        }
        said(Update::Installing);
        std::thread::sleep(self.pace);
        let mut m = demo::generate(1).remove(0);
        m.name = job.title.clone();
        let slug: String = job
            .title
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        m.id = format!("madeup.{}", slug.to_lowercase());
        m.author = "Made-up author".into();
        m.category = Category::Content;
        m.filed = Category::Content;
        m.workshop = job.kind != Kind::Git;
        m.git = job.kind == Kind::Git;
        m.local = job.kind == Kind::Git;
        let pulled = (job.update && job.kind == Kind::Git).then(|| super::Pulled {
            folder: std::path::PathBuf::from(&job.source),
            from: "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d".into(),
            to: "9f8e7d6c5b4a39281706f5e4d3c2b1a098765432".into(),
        });
        Ok(Landed {
            pulled,
            m,
            note: match job.kind {
                _ if job.update => tr("Updated (made up)").into(),
                Kind::Git => tr("Cloned into the game's Mods folder (made up)").into(),
                _ => tr("Downloaded into the game's Mods folder (made up)").into(),
            },
        })
    }

    /// Says it as Steam's own refusal reads, so a row picks out its part.
    fn unsubscribe(&self, ids: &[String]) -> Unsubscribed {
        std::thread::sleep(self.pace);
        let (refused, accepted): (Vec<&String>, Vec<&String>) =
            ids.iter().partition(|id| id.ends_with("13"));
        Unsubscribed {
            accepted: accepted.into_iter().cloned().collect(),
            problem: (!refused.is_empty()).then(|| {
                let each: Vec<String> = refused
                    .iter()
                    .map(|id| crate::tr!("{}: Steam refused it, access denied (15)", id))
                    .collect();
                crate::tr!("Steam did not do all it was asked: {}", each.join(", "))
            }),
        }
    }
}
