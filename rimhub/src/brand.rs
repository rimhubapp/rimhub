//! The app's name, in one place: renaming RimHub is a change to this file.

pub const NAME: &str = "RimHub";
/// The folder its own files live in, under the system's config folder.
pub const FOLDER: &str = "RimHub";
/// Names another layout file.
pub const LAYOUT_ENV: &str = "RIMHUB_LAYOUT";
/// The page on RimHub's website that says how to ask for deletion or a takedown of answers;
/// the privacy note links to it. Empty until the owner has decided where it lives.
// TODO: set once the website note exists (works-on.md, "Still open").
pub const PRIVACY_NOTE_URL: &str = "";
pub const TAGLINE: &str = "Your RimWorld mods, in one place";
/// RimHub is a GPL-3.0 fork: the engine underneath is RimStack's.
pub const CREDIT: &str = "Built on RimStack's engine (GPL-3.0)";
