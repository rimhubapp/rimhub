//! Is Progress Renderer there, and is it on? Worked out from the mod lists alone (no disk): a
//! mod is Progress Renderer by its package ID or by the Workshop folder it was installed from.

use rimstack_core::mods::list::Mod;

use crate::app::App;
use crate::model::Side;

/// The current Progress Renderer (Neptimus7's), the one RimHub sets up.
pub const PR_ID: &str = "2010777010";
pub const PR_PACKAGE: &str = "neptimus7.progressrenderer";
/// Lanilor's original: outdated, replaced by the one above.
pub const ORIGINAL_ID: &str = "1438693028";
/// What Progress Renderer needs.
pub const HARMONY_ID: &str = "2009463077";
/// Timelapse 2026: only ever mentioned.
pub const TIMELAPSE_2026_ID: &str = "3837588868";

/// What the mod says about the game version it was made for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Lists this game version or a newer one.
    Lists(String),
    /// Its newest listed version is older than the game's.
    Older(String),
    /// Lists none.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub uid: u32,
    pub name: String,
    /// The folder it is installed in: `Mod_<folder>_PrMod.xml` is its settings file.
    pub folder: String,
    pub fit: Fit,
}

impl Found {
    /// The settings file the game keeps for it.
    pub fn settings_file(&self) -> String {
        format!("Mod_{}_PrMod.xml", self.folder)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pr {
    /// Not installed (nor Lanilor's).
    Missing,
    /// Only Lanilor's original is installed.
    Original { uid: u32, name: String },
    /// Installed, not in the load order.
    Off(Found),
    /// In the load order.
    On(Found),
}

impl Pr {
    pub fn found(&self) -> Option<&Found> {
        match self {
            Pr::Off(f) | Pr::On(f) => Some(f),
            _ => None,
        }
    }

    pub fn key(&self) -> &'static str {
        match self {
            Pr::Missing => "missing",
            Pr::Original { .. } => "original",
            Pr::Off(_) => "off",
            Pr::On(_) => "on",
        }
    }
}

fn folder(app: &App, m: &Mod) -> Option<String> {
    let game = app.game.as_ref()?;
    Some(game.library.get(m.installed?)?.folder.clone())
}

enum Which {
    Current,
    Original,
}

fn which(app: &App, m: &Mod) -> Option<Which> {
    let id = m.id.to_lowercase();
    let folder = folder(app, m);
    let folder = folder.as_deref();
    if id == PR_PACKAGE || folder == Some(PR_ID) {
        Some(Which::Current)
    } else if folder == Some(ORIGINAL_ID) || id.ends_with(".progressrenderer") {
        Some(Which::Original)
    } else {
        None
    }
}

/// The state of Progress Renderer in the player's mods. The current one wins over Lanilor's, and
/// a copy in the load order over one that is off.
pub fn pr(app: &App) -> Pr {
    let mut original = None;
    let mut current: Option<(Side, u32)> = None;
    for side in Side::ALL {
        for &uid in app.mods.list(side) {
            let Some(m) = app.mods.get(uid) else { continue };
            match which(app, m) {
                Some(Which::Current) if current.is_none_or(|(s, _)| s == Side::Inactive) => {
                    current = Some((side, uid));
                }
                Some(Which::Original) if original.is_none() => original = Some(uid),
                _ => {}
            }
        }
    }
    if let Some((side, uid)) = current
        && let Some(m) = app.mods.get(uid)
    {
        let fit = match (
            m.latest_game.is_empty(),
            app.mods.is_outdated(&m.latest_game),
        ) {
            (true, _) => Fit::Unknown,
            (false, true) => Fit::Older(m.latest_game.clone()),
            (false, false) => Fit::Lists(m.latest_game.clone()),
        };
        let found = Found {
            uid,
            name: m.name.clone(),
            // A made-up mod has no folder: the Workshop one's name.
            folder: folder(app, m).unwrap_or_else(|| PR_ID.into()),
            fit,
        };
        return match side {
            Side::Active => Pr::On(found),
            Side::Inactive => Pr::Off(found),
        };
    }
    match original.and_then(|uid| Some((uid, app.mods.get(uid)?.name.clone()))) {
        Some((uid, name)) => Pr::Original { uid, name },
        None => Pr::Missing,
    }
}
