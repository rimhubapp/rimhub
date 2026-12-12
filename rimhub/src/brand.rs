//! The app's name, in one place: renaming RimHub is a change to this file.

pub const NAME: &str = "RimHub";
/// The folder its own files live in, under the system's config folder.
pub const FOLDER: &str = "RimHub";
/// Names another layout file.
pub const LAYOUT_ENV: &str = "RIMHUB_LAYOUT";
/// The page on RimHub's website that says how to ask for deletion or a takedown of answers;
/// the privacy note links to it.
pub const PRIVACY_NOTE_URL: &str = "https://rimhub.dev/privacy#delete";
/// The reports server a new install points at. Nothing is fetched from or sent to it until the
/// player turns the reports database on, and they can point it elsewhere or clear it.
pub const REPORTS_URL: &str = "https://api.rimhub.dev";
pub const TAGLINE: &str = "Your RimWorld mods, in one place";
/// RimHub is a GPL-3.0 fork: the engine underneath is RimStack's.
pub const CREDIT: &str = "Built on RimStack's engine (GPL-3.0)";
