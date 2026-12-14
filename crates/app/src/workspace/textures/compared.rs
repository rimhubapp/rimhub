use rimstack_core::base::sentence::Sentence;
use rimstack_core::mods::hidden;
use rimstack_core::mods::library::ModId;
use rimstack_core::rimworld::gametextures::Packed;
use rimstack_core::said;
use serde::Serialize;
use std::path::PathBuf;

#[derive(Serialize, Clone, PartialEq)]
pub struct Side {
    pub id: ModId,
    pub name: String,
    #[serde(skip)]
    pub folder: PathBuf,
}

#[derive(Serialize, Clone, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Shared {
    pub name: String,
    pub file: String,
    pub at: usize,
    #[serde(skip)]
    pub earlier: PathBuf,
    #[serde(skip)]
    pub later: PathBuf,
    /// On disk: a hidden one under its renamed name.
    pub earlier_shown: String,
    pub later_shown: String,
    pub earlier_bytes: u64,
    pub later_bytes: u64,
    pub keeps_earlier: bool,
    pub your_choice: bool,
    pub used: Sentence,
    pub later_name: String,
    /// The other active mods' own versions, which the game would turn to without the later one.
    #[serde(skip)]
    pub others: Vec<PathBuf>,
    /// The earlier one is in the game's own pack: `App::unpack` writes what is shown of it.
    #[serde(skip)]
    pub packed: Option<Packed>,
}

impl Shared {
    /// `None` for one in the game's own pack.
    pub fn on_disk(&self, earlier: bool) -> Option<&str> {
        match earlier {
            true => self.packed.is_none().then_some(&self.earlier_shown),
            false => Some(&self.later_shown),
        }
        .map(String::as_str)
    }
}

/// A texture both sides have.
pub(super) struct Pair {
    pub name: String,
    pub earlier: Held,
    pub later: Held,
    pub later_name: String,
    pub others: Vec<PathBuf>,
    pub packed: Option<Packed>,
}

/// One side's version of a texture.
pub(super) struct Held {
    pub file: PathBuf,
    pub hidden: bool,
    pub shown: String,
    pub bytes: u64,
}

impl Held {
    pub(super) fn of((file, hidden): (PathBuf, bool)) -> Self {
        let shown = match hidden {
            true => format!("{}{}", file.to_string_lossy(), hidden::SUFFIX),
            false => file.to_string_lossy().into_owned(),
        };
        Self {
            bytes: std::fs::metadata(&shown).map_or(0, |m| m.len()),
            file,
            hidden,
            shown,
        }
    }
}

#[derive(Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub earlier: Side,
    /// `None` where each texture has its own mod: every active one beside the game.
    pub later: Option<Side>,
    /// The mods of the later side and how many textures each has, the most first.
    pub mods: Vec<(String, usize)>,
    #[serde(skip)]
    pub textures: Vec<Shared>,
    pub total: usize,
    pub kept_earlier: usize,
    pub yours: usize,
}

impl Comparison {
    pub(super) fn of(earlier: Side, later: Option<Side>, both: impl Iterator<Item = Pair>) -> Self {
        let mut both: Vec<Pair> = both.collect();
        both.sort_by(|one, other| super::folders::order(&one.name, &other.name));
        let textures: Vec<Shared> = both
            .into_iter()
            .enumerate()
            .map(|(at, pair)| {
                let (name, one, other) = (pair.name, pair.earlier, pair.later);
                let keeps_earlier = other.hidden && !one.hidden;
                let your_choice = one.hidden || other.hidden;
                let user = match keeps_earlier {
                    true => &earlier.name,
                    false => &pair.later_name,
                };
                Shared {
                    file: name.rsplit('/').next().unwrap_or(&name).to_string(),
                    name,
                    at,
                    earlier: one.file,
                    later: other.file,
                    earlier_bytes: one.bytes,
                    later_bytes: other.bytes,
                    earlier_shown: one.shown,
                    later_shown: other.shown,
                    keeps_earlier,
                    your_choice,
                    used: match your_choice {
                        true => said!("{}, chosen", user),
                        false => Sentence::Plain(user.clone()),
                    },
                    later_name: pair.later_name,
                    others: pair.others,
                    packed: pair.packed,
                }
            })
            .collect();
        let mut mods = std::collections::BTreeMap::<&str, usize>::new();
        for texture in &textures {
            *mods.entry(&texture.later_name).or_default() += 1;
        }
        let mut mods: Vec<_> = mods.into_iter().map(|(m, n)| (m.to_string(), n)).collect();
        mods.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        Comparison {
            earlier,
            later,
            mods,
            total: textures.len(),
            kept_earlier: textures.iter().filter(|t| t.keeps_earlier).count(),
            yours: textures.iter().filter(|t| t.your_choice).count(),
            textures,
        }
    }

    /// By the texture's name, or its mod's where they are of several.
    pub fn filtered(&self, filter: &str) -> Vec<&Shared> {
        let filter = filter.trim().to_lowercase();
        self.textures
            .iter()
            .filter(|t| {
                t.name.to_lowercase().contains(&filter)
                    || self.later.is_none() && t.later_name.to_lowercase().contains(&filter)
            })
            .collect()
    }
}
