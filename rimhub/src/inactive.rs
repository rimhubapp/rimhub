//! The Inactive list's order and its "New" mods, as RimStack has them.
//!
//! **Order.** By category under headings (the default), or flat by one of RimStack's keys for
//! the inactive list (`SortKey`: name, author, version, package ID, updated, date added, size),
//! each way. Asking for the same key again turns it round, as RimStack's menu does
//! (`columns::pressed`). The choice is kept in `settings.json` as RimStack keeps it ("name",
//! "updated down"; `columns::kept`).
//!
//! **New.** RimStack's rule (`kept::new_mods`): the folders of every installed mod are recorded
//! in `seen.txt` when the game is started; a mod whose folder isn't in the record is new. With no
//! record at all, everything is recorded now, so nothing is new on a first run. RimHub keeps its
//! own `<data>/RimHub/seen.txt`, reading RimStack's until it has one, and records again when Play
//! starts the game or when asked (`new_seen`). Only a real window on an installed game reads or
//! writes it; made-up mods get a few made-up new ones, kept in memory.
//!
//! **Marks.** `sync` works out the filter's words that need the rest of the app (`is:new`,
//! `has:note`, `is:missing-deps`, `in:list:<name>`) and the reference list's mark, and hands
//! them to `Mods`.

use rimstack_core::base::translate::named;
use std::collections::HashSet;
use std::path::PathBuf;

use rimstack_core::kept::new_mods::Seen;
use rimstack_core::mods::columns;
use rimstack_core::mods::library::Library;
use rimstack_core::mods::list::{Mod, SortKey};

use crate::app::{Action, App};
use crate::filter::{self, Filter};
use crate::language::tr;
use crate::model::Side;
use crate::{tr, tr_n};

/// The keys the Inactive list can be ordered by, in the menu's order (RimStack's, without the
/// load order's own: activated, load time).
pub const KEYS: [SortKey; 8] = [
    SortKey::Group,
    SortKey::Name,
    SortKey::Author,
    SortKey::Version,
    SortKey::PackageId,
    SortKey::Updated,
    SortKey::Downloaded,
    SortKey::Size,
];

/// The mark on mods in the reference list (`reference::Reference`): not a filter word.
pub const REFERENCE: &str = "ref:list";

pub fn label(key: Option<SortKey>) -> &'static str {
    match key {
        None => named("Category"),
        Some(SortKey::Group) => named("Group"),
        Some(SortKey::Name) => named("Name"),
        Some(SortKey::Author) => named("Author"),
        Some(SortKey::Version) => named("Version"),
        Some(SortKey::PackageId) => named("Package ID"),
        Some(SortKey::Updated) => named("Updated"),
        Some(SortKey::Downloaded) => named("Date added"),
        Some(SortKey::Size) => named("Size"),
        Some(SortKey::Activated) => named("Activated"),
        Some(SortKey::Load) => named("Load time"),
    }
}

/// Which way an order runs, in words: "A to Z", "newest first".
pub fn way(key: SortKey, descending: bool) -> &'static str {
    match (key, descending) {
        (SortKey::Updated | SortKey::Downloaded | SortKey::Activated, true) => {
            named("newest first")
        }
        (SortKey::Updated | SortKey::Downloaded | SortKey::Activated, false) => {
            named("oldest first")
        }
        (SortKey::Load, true) => named("slowest first"),
        (SortKey::Load, false) => named("fastest first"),
        (SortKey::Size, true) => named("largest first"),
        (SortKey::Size, false) => named("smallest first"),
        (_, false) => named("A to Z"),
        (_, true) => named("Z to A"),
    }
}

/// The order shown, in words: "Category", "Updated, newest first".
pub fn said(order: Option<(SortKey, bool)>) -> String {
    match order {
        None => tr(label(None)).into(),
        Some((SortKey::Group, _)) => tr(label(Some(SortKey::Group))).into(),
        Some((key, down)) => format!("{}, {}", tr(label(Some(key))), tr(way(key, down))),
    }
}

/// What picking `key` in the menu leads to, as `columns::kept` writes it: the action's `by`.
pub fn then(now: Option<(SortKey, bool)>, key: Option<SortKey>) -> String {
    match key {
        None => String::new(),
        // Group has no way round: picking it again keeps it.
        Some(SortKey::Group) => columns::kept(Some((SortKey::Group, false))),
        key => columns::kept(columns::pressed(now, key).or(key.map(|k| (k, false)))),
    }
}

/// Reads an action's `by`: "" for category, else a key and "down" for descending.
pub fn parse(by: &str) -> Result<Option<(SortKey, bool)>, String> {
    let by = by.trim().to_lowercase();
    if by.is_empty() || by == "category" {
        return Ok(None);
    }
    match columns::from_kept(&by) {
        Some((SortKey::Group, _)) => Ok(Some((SortKey::Group, false))),
        Some((key, down)) if KEYS.contains(&key) => Ok(Some((key, down))),
        _ => Err(format!(
            "The Inactive list can't be ordered by {by:?}: try group, name, author, version, package, \
             updated, downloaded or size, with \"down\" for the other way"
        )),
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Value {
    Text(String),
    Number(u64),
}

fn value(m: &Mod, key: SortKey) -> Option<Value> {
    let text = |t: &str| (!t.is_empty()).then(|| Value::Text(t.to_lowercase()));
    match key {
        SortKey::Name => text(&m.name),
        SortKey::Author => text(&m.author),
        SortKey::Version => text(&m.version),
        SortKey::PackageId => text(&m.id),
        SortKey::Updated => m.updated.map(Value::Number),
        SortKey::Downloaded => m.downloaded.map(Value::Number),
        SortKey::Size => m.size.map(Value::Number),
        SortKey::Activated => m.activated.map(Value::Number),
        SortKey::Load => m.load_micros.map(|t| Value::Number(t.into())),
        // The first tag, as in the load order; untagged mods come last.
        SortKey::Group => text(&m.sub),
    }
}

/// Puts the inactive `list` in `order`: by category and name, or by a key with mods lacking it
/// last either way and ties by name (core's `GroupedList::arrange`).
pub fn arrange(all: &[Mod], list: &mut [u32], order: Option<(SortKey, bool)>) {
    let Some((key, down)) = order else {
        list.sort_by_cached_key(|&u| {
            let m = &all[u as usize];
            (m.category, m.name.to_lowercase())
        });
        return;
    };
    let mut keyed: Vec<((Option<Value>, String), u32)> = list
        .iter()
        .map(|&u| {
            let m = &all[u as usize];
            ((value(m, key), m.name.to_lowercase()), u)
        })
        .collect();
    keyed.sort_by(|((a, a_name), _), ((b, b_name), _)| {
        let by_value = if down { b.cmp(a) } else { a.cmp(b) };
        a.is_none()
            .cmp(&b.is_none())
            .then(by_value)
            .then_with(|| a_name.cmp(b_name))
    });
    for (slot, (_, u)) in list.iter_mut().zip(keyed) {
        *slot = u;
    }
}

/// What the "New" mark needs: the record and where it's kept.
#[derive(Default)]
pub struct Inactive {
    /// `<data>/RimHub/seen.txt`; `None` keeps the record for this run only.
    pub path: Option<PathBuf>,
    /// The folders seen when the game was last started; `None` for made-up mods.
    pub seen: Option<Seen>,
    /// The new mods, worked out from `seen` (or made up).
    pub new: HashSet<u32>,
    /// The filter menu's Categories submenu is open (view state).
    pub categories_open: bool,
}

/// RimHub's record and RimStack's, under the system's data folder.
pub fn default_files() -> (Option<PathBuf>, Option<PathBuf>) {
    let (own, rimstack) = crate::lists::default_dirs();
    let file = |lists: Option<PathBuf>| Some(lists?.parent()?.join("seen.txt"));
    (file(own), file(rimstack))
}

/// Every installed mod's folder, as RimStack records it.
fn folders(app: &App) -> Vec<String> {
    let Some(game) = &app.game else {
        return Vec::new();
    };
    game.library
        .installed
        .iter()
        .map(|m| m.path.to_string_lossy().into_owned())
        .collect()
}

fn work_out_new(app: &App, seen: &Seen) -> HashSet<u32> {
    let Some(game) = &app.game else {
        return HashSet::new();
    };
    Side::ALL
        .into_iter()
        .flat_map(|side| app.mods.list(side).iter().copied())
        .filter(|&uid| {
            let installed = app.mods.get(uid).and_then(|m| m.installed);
            let path = installed.and_then(|i| game.library.get(i)).map(|i| &i.path);
            path.is_some_and(|p| seen.is_new(&p.to_string_lossy()))
        })
        .collect()
}

/// Writes the record off the window's thread; in place without one (tests).
fn keep(path: Option<PathBuf>, seen: Seen, waker: Option<&rune::Waker>) {
    let Some(path) = path else { return };
    let write = move || {
        if let Err(why) = seen.write(&path) {
            eprintln!("rimhub: the record of seen mods wasn't kept: {why}");
        }
    };
    match waker {
        Some(_) => {
            std::thread::spawn(write);
        }
        None => write(),
    }
}

/// The record read for a real window on an installed game, the order from the settings, and the
/// marks handed to the lists. Run once the player's files are attached.
pub fn attach(app: &mut App, headless: bool) {
    if let Ok(order) = parse(&app.settings.prefs.inactive_order) {
        app.mods.set_inactive_by(order);
    }
    if app.game.is_some() && !headless {
        let (own, rimstack) = default_files();
        if let Some(own) = own {
            // Small, read once before the window opens, as the notes are.
            let mut seen = Seen::read(&own);
            if !seen.is_recorded()
                && let Some(theirs) = rimstack
            {
                seen = Seen::read(&theirs);
            }
            if !seen.is_recorded() {
                seen = Seen::of(folders(app));
                keep(Some(own.clone()), seen.clone(), app.waker.as_ref());
            }
            app.inactive.new = work_out_new(app, &seen);
            app.inactive.seen = Some(seen);
            app.inactive.path = Some(own);
        }
    } else if app.game.is_some() {
        // An installed game headless: nothing is read, so nothing is new.
        app.inactive = Inactive::default();
    }
    sync(app);
}

/// Every installed mod seen now: nothing is new until something is installed. Play does this
/// once the game has started.
pub fn see_all(app: &mut App) -> usize {
    let had = app.inactive.new.len();
    if app.game.is_some() && app.inactive.seen.is_some() {
        let seen = Seen::of(folders(app));
        keep(app.inactive.path.clone(), seen.clone(), app.waker.as_ref());
        app.inactive.seen = Some(seen);
    }
    app.inactive.new.clear();
    sync(app);
    had
}

/// A few made-up mods as new, and made-up Workshop facts (dates, sizes, where each came from,
/// code), so the orders and the filter's words have something to show.
pub fn made_up_facts(all: &mut [Mod]) {
    const DAY: u64 = 24 * 3600;
    let now = crate::columns::MADE_UP_NOW;
    for (i, m) in all.iter_mut().enumerate() {
        let n = i as u64;
        m.workshop = i % 5 != 0;
        m.local = i % 5 == 0 && i % 15 != 0;
        m.git = i % 15 == 0;
        m.code = i % 3 == 0;
        m.downloaded = Some(now - (n * 7919 % 900) * DAY);
        // Every 19th is in the made-up load order: only those have been loaded and timed.
        if i % 19 == 0 {
            m.activated = Some(now - (n * 331 % 200) * DAY);
            m.load_micros = (i % 7 != 3).then(|| 4_000 + (n * 48_611 % 1_900_000) as u32);
        }
        if m.workshop {
            m.updated = Some(now - (n * 104_729 % 1400) * DAY);
        }
        m.size = Some(40_000 + n * 2_654_435 % 180_000_000);
    }
}

pub fn made_up(app: &mut App) {
    let new: HashSet<u32> = app
        .mods
        .list(Side::Inactive)
        .iter()
        .copied()
        .filter(|u| u % 97 == 5)
        .collect();
    app.inactive.new = new;
    sync(app);
}

/// Workshop mods' update times and sizes from Steam's record (`appworkshop_294100.acf`), as
/// RimStack reads them for its Updated and Size orders. Read with the library, before the window.
pub fn steam_facts(library: &mut Library, found: &rimstack_core::rimworld::paths::Paths) {
    use rimstack_core::rimworld::workshop;
    let record = found
        .steam_record()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .unwrap_or_default();
    if record.is_empty() {
        return;
    }
    let (times, sizes) = (
        workshop::installed_times(&record),
        workshop::installed_sizes(&record),
    );
    let folders = |list: &[Mod]| -> Vec<Option<String>> {
        list.iter()
            .map(|m| {
                let i = m.installed.filter(|_| m.workshop)?;
                Some(library.get(i)?.folder.clone())
            })
            .collect()
    };
    let (active, inactive) = (folders(&library.active), folders(&library.inactive));
    for (list, folders) in [
        (&mut library.active, active),
        (&mut library.inactive, inactive),
    ] {
        for (m, folder) in list.iter_mut().zip(folders) {
            if let Some(folder) = folder {
                m.updated = times.get(&folder).copied();
                m.size = sizes.get(&folder).copied();
            }
        }
    }
}

/// Hands `Mods` the sets its filter words and marks read: the new mods, and whatever the filter
/// asks for now (`has:note`, `is:missing-deps`, `in:list:<name>`), plus the reference list's
/// mods. Cheap unless the filter asks; run after every action and filter edit.
pub fn refresh_new(app: &mut App) {
    if let Some(seen) = &app.inactive.seen {
        app.inactive.new = work_out_new(app, seen);
    }
}

pub fn sync(app: &mut App) {
    let new = app.inactive.new.clone();
    app.mods.set_marked(filter::NEW, new);
    let asked: Vec<String> = Filter::parse(app.mods.filter())
        .marked_words()
        .map(str::to_string)
        .collect();
    let mut sets: Vec<(String, HashSet<u32>)> = Vec::new();
    if asked.iter().any(|w| w == filter::NOTE) {
        let noted = all_uids(app)
            .filter(|&u| app.note_of(u).is_some())
            .collect();
        sets.push((filter::NOTE.into(), noted));
    }
    if asked.iter().any(|w| w == filter::MISSING_DEPS) {
        let graph = app.deps();
        let missing = all_uids(app)
            .filter(|&u| graph.of(u).missing_count > 0)
            .collect();
        drop(graph);
        sets.push((filter::MISSING_DEPS.into(), missing));
    }
    if asked
        .iter()
        .any(|w| w == filter::ERRORS || w == filter::WARNINGS)
    {
        let (errors, warnings) = app.issues();
        sets.push((
            filter::ERRORS.into(),
            errors.iter().map(|p| p.uid).collect(),
        ));
        sets.push((
            filter::WARNINGS.into(),
            warnings.iter().map(|p| p.uid).collect(),
        ));
    }
    if asked.iter().any(|w| w == filter::CONFLICT) {
        let sharing = app
            .textures
            .pairs()
            .iter()
            .flat_map(|p| [p.earlier, p.later])
            .collect();
        sets.push((filter::CONFLICT.into(), sharing));
    }
    if asked.iter().any(|w| w == filter::REPLACED) {
        let replaced = all_uids(app)
            .filter(|&uid| crate::community::replacement(app, uid).is_some())
            .collect();
        sets.push((filter::REPLACED.into(), replaced));
    }
    if asked.iter().any(|w| w == filter::UPDATED) {
        let waiting = all_uids(app)
            .filter(|&u| crate::mod_updates::remote::waiting_for(app, u))
            .collect();
        sets.push((filter::UPDATED.into(), waiting));
    }
    for word in asked.iter().filter(|w| w.starts_with(filter::IN_LIST)) {
        let set = app
            .lists
            .kept
            .iter()
            .find(|k| filter::list_word(&k.name) == *word)
            .map(|k| in_list(app, &k.ids))
            .unwrap_or_default();
        sets.push((word.clone(), set));
    }
    let reference = app
        .reference
        .list
        .as_deref()
        .and_then(|name| app.lists.find(name))
        .map(|k| in_list(app, &k.ids))
        .unwrap_or_default();
    sets.push((REFERENCE.into(), reference));
    for (word, set) in sets {
        app.mods.set_marked(&word, set);
    }
}

/// The new mods still inactive, in the Inactive list's order: what the New tab counts and
/// "Activate all" takes (RimStack's `fresh`).
pub fn new_inactive(app: &App) -> Vec<u32> {
    app.mods
        .list(Side::Inactive)
        .iter()
        .copied()
        .filter(|&u| app.mods.is_marked(filter::NEW, u))
        .collect()
}

/// Whether the filter shows only the new mods: the New tab is the one picked.
pub fn showing_new(app: &App) -> bool {
    app.filter_pills.iter().any(|p| p == filter::NEW)
}

fn all_uids(app: &App) -> impl Iterator<Item = u32> + '_ {
    Side::ALL
        .into_iter()
        .flat_map(|side| app.mods.list(side).iter().copied())
}

/// The mods a list names, by the ID lists name them by (`lists::id_of`).
pub fn in_list(app: &App, ids: &[String]) -> HashSet<u32> {
    let wanted: HashSet<String> = ids
        .iter()
        .map(|id| rimstack_core::rimworld::id::fold(id))
        .collect();
    all_uids(app)
        .filter(|&uid| {
            app.mods.get(uid).is_some_and(|m| {
                let id = crate::lists::id_of(m);
                let split = rimstack_core::rimworld::id::split_steam(&id).0;
                wanted.contains(&id) || wanted.contains(&split)
            })
        })
        .collect()
}

/// The order, the new mods and the filter's words in `--describe`.
pub fn describe(app: &App) -> serde_json::Value {
    serde_json::json!({
        "order": columns::kept(app.mods.inactive_by()),
        "order_said": said(app.mods.inactive_by()),
        "order_keys": KEYS.map(SortKey::key),
        "new": app.inactive.new.len(),
        "new_recorded": app.inactive.seen.is_some(),
        "filter_words": filter::WORDS.iter().map(|w| serde_json::json!({"word": w.word, "label": w.label, "about": w.about})).collect::<Vec<_>>(),
        "filter_valued": filter::VALUED.iter().map(|(w, about)| serde_json::json!({"word": w, "about": about})).collect::<Vec<_>>(),
    })
}

/// Handles the Inactive list's actions for `App::run`.
pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::InactiveOrder { by } => {
            let order = parse(by)?;
            app.mods.set_inactive_by(order);
            app.settings.prefs.inactive_order = columns::kept(order);
            app.settings.changed();
            Ok(crate::tr!(
                "Inactive mods ordered by {}",
                said(order).to_lowercase()
            ))
        }
        Action::NewSeen => {
            let had = see_all(app);
            // Nothing is new now, so the New tab's filter would show nothing.
            filter::remove(app, filter::NEW);
            Ok(match had {
                0 => tr("No mod was new").into(),
                n => tr_n!(n, "{} new mod marked as seen", "{} new mods marked as seen"),
            })
        }
        Action::FilterRemove { word } => {
            if !filter::remove(app, word) {
                return Err(tr!("The filter has no {}", word.trim()));
            }
            Ok(tr!("Took {} out of the filter", word.trim().to_lowercase()))
        }
        Action::NewShow { on: true } => {
            let n = new_inactive(app).len();
            if n == 0 {
                return Err(tr("No inactive mod is new").into());
            }
            filter::add(app, filter::NEW);
            Ok(tr_n!(
                n,
                "Showing the {} new mod",
                "Showing the {} new mods"
            ))
        }
        Action::NewShow { on: false } => {
            filter::remove(app, filter::NEW);
            Ok(tr("Showing every mod").into())
        }
        Action::NewActivate => {
            let new = new_inactive(app);
            if new.is_empty() {
                return Err(tr("No inactive mod is new").into());
            }
            // The list changes, so a sort on show no longer fits it (as `App::run` does for
            // `ActivateMods`).
            app.sort = None;
            let mods = new.iter().map(|u| format!("#{u}")).collect();
            crate::selection::run(app, &Action::ActivateMods { mods })
        }
        _ => Err(tr("Not an Inactive list action").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_puts_its_terms_in_pills_and_each_comes_out_alone() {
        let mut a = App::demo();
        a.apply(&Action::Filter {
            text: "Fluffy is:workshop !has:code author:".into(),
        })
        .unwrap();
        assert_eq!(a.filter_pills, ["is:workshop", "!has:code"]);
        assert_eq!(a.filter.text, "Fluffy author:");
        assert_eq!(a.mods.filter(), "is:workshop !has:code fluffy author:");
        a.apply(&Action::FilterRemove {
            word: "!HAS:CODE".into(),
        })
        .unwrap();
        assert_eq!(a.filter_pills, ["is:workshop"]);
        assert_eq!(a.filter.text, "Fluffy author:", "what's typed stays");
        assert_eq!(a.mods.filter(), "is:workshop fluffy author:");
        assert!(
            a.apply(&Action::FilterRemove {
                word: "is:git".into()
            })
            .is_err()
        );
        // Typing, as the box does it: a term becomes a pill once a space finishes it.
        a.filter = rune::TextEdit::new("Fluffy is:local");
        filter::typed(&mut a);
        assert_eq!(a.filter_pills, ["is:workshop"]);
        a.filter = rune::TextEdit::new("Fluffy is:local ");
        filter::typed(&mut a);
        assert_eq!(a.filter_pills, ["is:workshop", "is:local"]);
        assert_eq!(a.filter.text, "Fluffy ");
        assert_eq!(a.mods.filter(), "is:workshop is:local fluffy");
    }

    #[test]
    fn the_new_tab_shows_activates_and_sees_the_new_mods() {
        let mut a = App::demo();
        let new = new_inactive(&a);
        assert!(!new.is_empty(), "made-up mods have some new");
        a.apply(&Action::Filter {
            text: "!has:code".into(),
        })
        .unwrap();
        a.apply(&Action::NewShow { on: true }).unwrap();
        assert!(showing_new(&a));
        assert_eq!(a.filter_pills, ["!has:code", "is:new"]);
        a.apply(&Action::NewShow { on: false }).unwrap();
        assert_eq!(a.filter_pills, ["!has:code"], "All leaves the other pills");

        a.apply(&Action::Filter {
            text: String::new(),
        })
        .unwrap();
        a.apply(&Action::NewShow { on: true }).unwrap();
        assert_eq!(a.mods.matched(Side::Inactive), new.len());
        let undo = a.mods.undo_len();
        a.apply(&Action::NewActivate).unwrap();
        assert!(new_inactive(&a).is_empty());
        assert!(new.iter().all(|&u| {
            a.mods
                .place(u)
                .is_some_and(|(side, _)| side == Side::Active)
        }));
        assert_eq!(a.mods.undo_len(), undo + 1, "one undo step");
        assert!(a.apply(&Action::NewActivate).is_err());
        assert!(a.apply(&Action::NewShow { on: true }).is_err());
        a.apply(&Action::Undo).unwrap();
        assert_eq!(new_inactive(&a), new);

        // Seen: nothing is new, and the New filter goes with it.
        a.apply(&Action::NewSeen).unwrap();
        assert!(new_inactive(&a).is_empty());
        assert!(!showing_new(&a));
        assert!(a.filter_pills.is_empty());
    }

    #[test]
    fn picking_a_key_again_turns_it_and_category_is_the_default() {
        assert_eq!(then(None, Some(SortKey::Name)), "name");
        let by_name = parse("name").unwrap();
        assert_eq!(then(by_name, Some(SortKey::Name)), "name down");
        assert_eq!(then(None, Some(SortKey::Updated)), "updated down");
        assert_eq!(then(by_name, None), "");
        assert_eq!(parse("").unwrap(), None);
        assert!(parse("load").is_err());
        assert!(parse("nonsense").is_err());
    }

    #[test]
    fn mods_without_the_value_go_last_either_way() {
        let mut all = rimstack_core::mods::demo::generate(4);
        all[0].size = Some(10);
        all[2].size = Some(30);
        let mut list = vec![0, 1, 2, 3];
        arrange(&all, &mut list, Some((SortKey::Size, true)));
        assert_eq!(&list[..2], &[2, 0]);
        arrange(&all, &mut list, Some((SortKey::Size, false)));
        assert_eq!(&list[..2], &[0, 2]);
    }

    #[test]
    fn the_tags_column_orders_by_first_tag_with_untagged_last() {
        let mut all = rimstack_core::mods::demo::generate(4);
        all[1].sub = "Raids".into();
        all[3].sub = "Late game".into();
        let mut list = vec![0, 1, 2, 3];
        arrange(&all, &mut list, Some((SortKey::Group, false)));
        assert_eq!(&list[..2], &[3, 1]);
        assert_eq!(
            crate::prefs::ModColumn::Tags.sort_key(),
            Some(SortKey::Group)
        );
        assert!(crate::prefs::ModColumn::Tags.starts_hidden());
        assert!(parse("group").is_ok());
    }
}
