//! The load order's columns: how the list is shown by one of them, how wide each is, and the
//! values RimHub has to go and measure (load times, folder sizes, since when a mod is active).
//!
//! **Sorting is a view**, as in RimStack (`GroupedList::show_by`): the load order never changes,
//! and moving mods by hand is refused until the list is back in load order. It isn't kept between
//! runs; the Inactive list's order is (`crate::inactive`).
//!
//! **Measuring** runs off the window's thread. Load times are what the Loading Progress mod wrote
//! at the game's last start; sizes come from Steam's record, and any mod without one has its
//! folder added up, only while something shows or orders by size. **Activated** is RimStack's
//! record (`kept::activated`), kept as RimHub's own `activated.json`.

use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::SystemTime;

use rimstack_core::base::sizes::of_bytes;
use rimstack_core::kept::activated::{self, Since};
use rimstack_core::mods::columns as kept;
use rimstack_core::mods::list::{Mod, SortKey};
use rimstack_core::rimworld::id::fold;
use rimstack_core::rimworld::startup::{self, Measured};

use crate::app::{Action, App};
use crate::language::{put, tr};
use crate::model::Side;
use crate::prefs::ModColumn;
use crate::tr;

/// The made-up mods' "now", so snapshots and tests are the same every run.
pub const MADE_UP_NOW: u64 = 1_780_000_000;

/// The keys the load order can be shown by, in the Order menu's order.
pub const KEYS: [SortKey; 10] = [
    SortKey::Group,
    SortKey::Load,
    SortKey::Name,
    SortKey::Author,
    SortKey::Version,
    SortKey::PackageId,
    SortKey::Updated,
    SortKey::Downloaded,
    SortKey::Activated,
    SortKey::Size,
];

/// What a row takes besides its columns: padding, the number, glyph, preview and their gaps.
const ACTIVE_FIXED: f32 = 17.0 + 14.0 + 26.0 + 13.0 + 52.0 + 3.0 * GAP;
const INACTIVE_FIXED: f32 = 19.0 + 10.0 + 13.0 + GAP;
const GAP: f32 = 8.0;
/// The least room columns leave the name before they give way.
const NAME_KEEP: f32 = 120.0;
const WIDEST: u16 = 360;
/// The least an author column keeps, so a name like "Sarg Bjornson" is read before the name of a
/// mod is: the free room is shared, but never below this.
pub const AUTHOR_MIN: f32 = 76.0;
/// Folder sizes remembered at most: well past any library, and each is a path and a number.
const MOST_SIZES: usize = 8192;
/// Folder sizes handed back at a time, so a long measure fills in as it goes.
const BATCH: usize = 64;

/// A column's usual width (`None`: it shares the room with the name) and its least.
fn width_of(column: ModColumn) -> (Option<f32>, f32) {
    match column {
        ModColumn::Author => (None, AUTHOR_MIN),
        ModColumn::Version => (Some(60.0), 54.0),
        ModColumn::Load => (Some(56.0), 44.0),
        ModColumn::Updated | ModColumn::Downloaded | ModColumn::Activated => (Some(96.0), 56.0),
        ModColumn::Size => (Some(60.0), 48.0),
        ModColumn::Dependencies => (Some(48.0), 40.0),
        ModColumn::Tags => (Some(110.0), 56.0),
    }
}

/// The columns a load order of `room` points shows, each with its width, and those left out for
/// lack of room.
#[derive(Debug, Default, PartialEq)]
pub struct Fit {
    pub shown: Vec<(ModColumn, Option<f32>)>,
    pub dropped: Vec<ModColumn>,
}

/// Narrow, columns first shrink toward their least, and then give way one at a time, the ones
/// said by other means first: nothing is ever cut off at the edge. A `room` of 0 isn't known yet.
fn fit(wanted: &[ModColumn], widths: &BTreeMap<ModColumn, u16>, room: f32, side: Side) -> Fit {
    use ModColumn::*;
    const GIVES_WAY: [ModColumn; 9] = [
        Activated,
        Downloaded,
        Updated,
        Tags,
        Size,
        Author,
        Version,
        Load,
        Dependencies,
    ];
    let mut shown: Vec<(ModColumn, Option<f32>)> = wanted
        .iter()
        .map(|&c| {
            let kept = widths.get(&c).map(|&w| f32::from(w));
            (c, kept.or(width_of(c).0))
        })
        .collect();
    let mut dropped = Vec::new();
    if room <= 0.0 {
        return Fit { shown, dropped };
    }
    let fixed = match side {
        Side::Active => ACTIVE_FIXED,
        Side::Inactive => INACTIVE_FIXED,
    };
    let spare = room - fixed - NAME_KEEP;
    let least = |c: ModColumn| width_of(c).1 + GAP;
    for column in GIVES_WAY {
        if shown.iter().map(|&(c, _)| least(c)).sum::<f32>() <= spare {
            break;
        }
        if let Some(at) = shown.iter().position(|&(c, _)| c == column) {
            shown.remove(at);
            dropped.push(column);
        }
    }
    let need = |&(c, w): &(ModColumn, Option<f32>)| w.map_or(least(c), |w| w + GAP);
    let (wide, floor) = (
        shown.iter().map(need).sum::<f32>(),
        shown.iter().map(|&(c, _)| least(c)).sum::<f32>(),
    );
    if wide > spare && wide > floor {
        let part = ((wide - spare) / (wide - floor)).min(1.0);
        for (column, width) in &mut shown {
            if let Some(w) = width {
                let low = width_of(*column).1;
                *w -= (*w - low).max(0.0) * part;
            }
        }
    }
    Fit { shown, dropped }
}

/// Whether load times are known or still being read: without any, Load isn't a column.
pub fn timed(app: &App) -> bool {
    match &app.columns.loads {
        Some(loads) => !loads.by_mod.is_empty(),
        None => true,
    }
}

/// The columns on show now, fitted to the list's last drawn width.
pub fn shown(app: &App, side: Side) -> Fit {
    let mut wanted = app.settings.prefs.shown_columns();
    // Load times come from games that ran with the mod on, so an inactive row has none: the
    // column would be 64 points of dashes that the author and name could use.
    if !timed(app) || side == Side::Inactive {
        wanted.retain(|&c| c != ModColumn::Load);
    }
    fit(
        &wanted,
        &app.settings.prefs.column_widths,
        app.columns.room[side.index()],
        side,
    )
}

pub fn compact_active_header(app: &App) -> bool {
    app.columns.room[Side::Active.index()] < 440.0
        // Its issues chip and hunt chip are wide: undo and redo go before the title is cut.
        || (app.columns.room[Side::Active.index()] < 500.0 && has_header_chips(app))
        // With Inactive closed the filter box sits here too.
        || (app.columns.room[Side::Active.index()] < 580.0
            && has_header_chips(app)
            && !app.layout.contains(&crate::layout::Panel::Inactive))
}

fn has_header_chips(app: &App) -> bool {
    let (errors, advisories) = app.issues();
    app.hunt.is_some() || !errors.is_empty() || !advisories.is_empty()
}

/// Whether `side`'s header is too narrow for the filter's hint: the box shrinks to its magnifier.
/// A room of 0 isn't measured yet, and doesn't count as narrow.
pub fn narrow_header(app: &App, side: Side) -> bool {
    let room = app.columns.room[side.index()];
    room > 0.0 && room < 350.0
}

pub fn now(app: &App) -> u64 {
    match app.game {
        None => MADE_UP_NOW,
        Some(_) => clock(),
    }
}

fn clock() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A mod's value in `column`: "…" while it's still being measured, "—" where there is none.
pub fn said(app: &App, m: &Mod, column: ModColumn, now: u64) -> String {
    let ago = |at: Option<u64>| {
        at.map(|at| put(&rimstack_core::base::elapsed::ago(now.saturating_sub(at))))
    };
    let installed = app.game.is_some();
    let (value, pending) = match column {
        ModColumn::Author => return m.author.clone(),
        ModColumn::Version => return m.version.clone(),
        ModColumn::Dependencies => return String::new(),
        ModColumn::Tags => {
            return if m.tags.is_empty() {
                "—".to_owned()
            } else {
                m.tags.join(", ")
            };
        }
        ModColumn::Load => (
            m.load_micros
                .map(|t| startup::seconds(f64::from(t) / 1000.0)),
            installed && app.columns.loads.is_none(),
        ),
        ModColumn::Updated => (ago(m.updated), false),
        ModColumn::Downloaded => (ago(m.downloaded), false),
        ModColumn::Activated => (ago(m.activated), false),
        ModColumn::Size => (
            m.size.map(|bytes| put(&of_bytes(bytes))),
            installed && !app.columns.done,
        ),
    };
    value.unwrap_or_else(|| if pending { "…" } else { "—" }.to_owned())
}

/// What a click on a heading asks for: the key, then the other way round, then the load order
/// again (`columns::pressed`). Load times start with the slowest, which is what they're for.
pub fn pressed(now: Option<(SortKey, bool)>, key: SortKey) -> Option<(SortKey, bool)> {
    if key != SortKey::Load {
        return kept::pressed(now, Some(key));
    }
    match now {
        Some((SortKey::Load, true)) => Some((key, false)),
        Some((SortKey::Load, false)) => None,
        _ => Some((key, true)),
    }
}

/// Reads an action's `by`: "" for the load order itself, else a key and "down" for descending.
pub fn parse(by: &str) -> Result<Option<(SortKey, bool)>, String> {
    let by = by.trim().to_lowercase();
    if by.is_empty() {
        return Ok(None);
    }
    match kept::from_kept(&by) {
        Some((key, down)) if KEYS.contains(&key) => Ok(Some((key, down))),
        _ => Err(tr!(
            "The load order can't be shown by {}",
            format!("{by:?}")
        )),
    }
}

/// Handles the columns' actions for `App::run`.
pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::ActiveOrder { by } => {
            let order = parse(by)?;
            app.mods.set_active_by(order);
            Ok(match order {
                None => tr("Showing the load order").into(),
                Some(_) => tr!(
                    "Showing the load order by {}; the order itself is unchanged",
                    crate::inactive::said(order).to_lowercase()
                ),
            })
        }
        Action::ModColumnWidth { column, width } => {
            let widths = &mut app.settings.prefs.column_widths;
            match width {
                Some(w) => {
                    let w = (*w).clamp(width_of(*column).1 as u16, WIDEST);
                    widths.insert(*column, w);
                }
                None => {
                    widths.remove(column);
                }
            }
            app.settings.changed();
            Ok(match width {
                Some(_) => tr!("Resized the {} column", tr(column.label())),
                None => tr!("Reset the {} column's width", tr(column.label())),
            })
        }
        Action::ModColumnsReset => {
            app.settings.prefs.column_widths.clear();
            app.settings.prefs.column_order.clear();
            app.settings.changed();
            Ok(tr("Column widths and order are back to usual").into())
        }
        _ => unreachable!("only the columns' actions reach here"),
    }
}

/// What measuring has found, and what the header was last drawn as.
#[derive(Default)]
pub struct Columns {
    /// Each list header's width, and each column's, as last drawn.
    pub room: [f32; 2],
    pub drawn: HashMap<(Side, ModColumn), f32>,
    /// The load times read; `None` until they were.
    pub loads: Option<Measured>,
    sizes: HashMap<PathBuf, u64>,
    /// Since when each mod of the saved order has been in it; `None` keeps no record.
    activated: Option<Since>,
    activated_file: Option<PathBuf>,
    job: Option<Receiver<Found>>,
    /// What the last measure was started for.
    stamp: Option<u64>,
    /// That measure finished: what it didn't find has no value.
    done: bool,
}

impl Columns {
    /// What rows show beside the mods' own values: "…" turns to "—" once measuring ends.
    pub fn known(&self) -> (bool, bool) {
        (self.loads.is_some(), self.done)
    }

    /// The library was read anew: a folder may hold something else now.
    pub fn forget_sizes(&mut self) {
        self.sizes.clear();
    }
}

enum Found {
    Loads(Measured),
    Sizes(Vec<(PathBuf, u64)>),
}

/// The load times the game recorded; none of an older game's.
pub fn measured(config: &Path, game: Option<&Path>) -> Measured {
    let written = |file: PathBuf| std::fs::metadata(file).and_then(|m| m.modified()).ok();
    let report = written(config.join("StartupImpactData.xml"));
    let updated = game.and_then(|game| written(game.join("Version.txt")));
    if matches!((report, updated), (Some(r), Some(u)) if r < u) {
        return Measured::default();
    }
    startup::read(config)
}

/// A folder's files added up; links aren't followed, so nothing is counted from outside it.
fn folder_size(folder: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => folder_size(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

/// Load times, then the folders' sizes in batches; stops once nobody listens.
fn measure(
    config: Option<PathBuf>,
    game: Option<PathBuf>,
    folders: Vec<PathBuf>,
    say: impl Fn(Found) -> bool,
) {
    let loads = config.map(|c| measured(&c, game.as_deref()));
    if !say(Found::Loads(loads.unwrap_or_default())) {
        return;
    }
    for batch in folders.chunks(BATCH) {
        let sizes = batch.iter().map(|f| (f.clone(), folder_size(f))).collect();
        if !say(Found::Sizes(sizes)) {
            return;
        }
    }
}

fn wants_sizes(app: &App) -> bool {
    let by_size = |by: Option<(SortKey, bool)>| by.is_some_and(|(k, _)| k == SortKey::Size);
    app.settings.prefs.shows_column(ModColumn::Size)
        || by_size(app.mods.active_by())
        || by_size(app.mods.inactive_by())
}

/// Starts a measure when the mods, the game's running or the wish for sizes changed, and takes in
/// what it found. Without a window (tests, `--describe`) it runs at once. True when something
/// landed.
pub fn poll(app: &mut App) -> bool {
    let Some(game) = &app.game else {
        return false;
    };
    let sizes = wants_sizes(app);
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (game.mod_stamp, app.live.running, sizes).hash(&mut hash);
    let stamp = Some(hash.finish());
    if app.columns.stamp != stamp {
        app.columns.stamp = stamp;
        app.columns.done = false;
        let folders: Vec<PathBuf> = Side::ALL
            .into_iter()
            .filter(|_| sizes)
            .flat_map(|side| app.mods.list(side).iter())
            .filter_map(|&u| app.mods.get(u))
            .filter(|m| m.size.is_none())
            .filter_map(|m| Some(game.library.get(m.installed?)?.path.clone()))
            .collect();
        let (config, dir) = (game.paths.config.clone(), game.paths.game.clone());
        let (tx, rx) = channel();
        app.columns.job = Some(rx);
        match app.waker.clone() {
            Some(waker) => {
                std::thread::spawn(move || {
                    measure(config, dir, folders, |found| {
                        let heard = tx.send(found).is_ok();
                        waker();
                        heard
                    });
                    drop(tx);
                    waker();
                });
            }
            None => measure(config, dir, folders, |found| tx.send(found).is_ok()),
        }
    }
    let mut landed = false;
    while let Some(job) = &app.columns.job {
        match job.try_recv() {
            Ok(Found::Loads(loads)) => app.columns.loads = Some(loads),
            Ok(Found::Sizes(sizes)) => {
                if app.columns.sizes.len() + sizes.len() > MOST_SIZES {
                    app.columns.sizes.clear();
                }
                app.columns.sizes.extend(sizes);
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                app.columns.job = None;
                app.columns.done = true;
            }
        }
        landed = true;
    }
    if landed {
        learn(app);
    }
    landed
}

/// Puts what was measured and recorded onto the mods. Run again whenever the library is re-read
/// or the saved order changes.
pub fn learn(app: &mut App) {
    let Some(game) = &app.game else { return };
    let columns = &mut app.columns;
    if let Some(since) = &mut columns.activated
        && activated::follow(since, &game.saved_ids, clock())
    {
        keep(
            columns.activated_file.clone(),
            since.clone(),
            app.waker.is_some(),
        );
    }
    app.mods.learn(|_, m| {
        let before = (m.load_micros, m.size, m.activated);
        if let Some(loads) = &columns.loads {
            m.load_micros = loads.of(&m.id).map(|ms| (ms * 1000.0) as u32);
        }
        if m.size.is_none() {
            let installed = m.installed.and_then(|i| game.library.get(i));
            m.size = installed.and_then(|i| columns.sizes.get(&i.path).copied());
        }
        if let Some(since) = &columns.activated {
            m.activated = since.get(&fold(&m.id)).copied();
        }
        before != (m.load_micros, m.size, m.activated)
    });
}

/// Writes the record off the window's thread; in place without one (tests).
fn keep(file: Option<PathBuf>, since: Since, background: bool) {
    let Some(file) = file else { return };
    let write = move || {
        if let Err(why) = activated::write(&file, &since) {
            eprintln!("rimhub: since when mods are active wasn't kept: {why}");
        }
    };
    match background {
        true => drop(std::thread::spawn(write)),
        false => write(),
    }
}

/// The record of activations, from RimHub's file, else RimStack's, else started from the game's
/// recorded starts. Only a real window on an installed game keeps one.
pub fn attach(app: &mut App, headless: bool) {
    app.columns = Columns::default();
    if let Some(game) = &app.game
        && !headless
    {
        let (own, rimstack) = crate::lists::default_dirs();
        let file = |lists: Option<PathBuf>| Some(lists?.parent()?.join("activated.json"));
        if let Some(own) = file(own) {
            let since = activated::read(&own)
                .or_else(|| activated::read(&file(rimstack)?))
                .unwrap_or_else(|| {
                    let launches = app
                        .logs
                        .store
                        .as_ref()
                        .map(|s| rimstack_core::kept::launches::read(&s.file()))
                        .unwrap_or_default();
                    activated::first(&game.saved_ids, &launches, clock())
                });
            keep(Some(own.clone()), since.clone(), app.waker.is_some());
            app.columns.activated = Some(since);
            app.columns.activated_file = Some(own);
        }
    }
    learn(app);
}

pub fn describe(app: &App) -> serde_json::Value {
    let fit = shown(app, Side::Active);
    serde_json::json!({
        "load_order_shown_by": kept::kept(app.mods.active_by()),
        "order_keys": KEYS.map(SortKey::key),
        "columns": fit.shown.iter().map(|(c, w)| serde_json::json!({"column": c.key(), "width": w})).collect::<Vec<_>>(),
        "no_room": fit.dropped.iter().map(|c| c.key()).collect::<Vec<_>>(),
        "measuring": app.columns.job.is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Row;

    fn shown_mods(app: &App) -> Vec<u32> {
        app.mods
            .rows(Side::Active)
            .iter()
            .filter_map(|r| match r {
                Row::Mod(uid) => Some(*uid),
                _ => None,
            })
            .collect()
    }

    fn by(app: &mut App, by: &str) -> Result<(), String> {
        app.apply(&Action::ActiveOrder { by: by.into() })
    }

    #[test]
    fn showing_by_a_column_leaves_the_load_order_alone() {
        let mut app = App::demo();
        let order = app.mods.list(Side::Active).to_vec();
        let headed = shown_mods(&app);
        by(&mut app, "size down").unwrap();
        assert_eq!(app.mods.list(Side::Active), order);
        assert_eq!(app.mods.changes(), 0);
        let sizes: Vec<_> = shown_mods(&app)
            .iter()
            .map(|&u| app.mods.get(u).unwrap().size)
            .collect();
        assert!(sizes.windows(2).all(|w| w[0] >= w[1]), "{sizes:?}");
        // Slowest first, and the unmeasured last.
        by(&mut app, "load down").unwrap();
        let loads: Vec<_> = shown_mods(&app)
            .iter()
            .map(|&u| app.mods.get(u).unwrap().load_micros)
            .collect();
        let measured = loads.iter().flatten().count();
        assert!(measured > 0 && measured < loads.len());
        assert!(loads[..measured].windows(2).all(|w| w[0] >= w[1]));
        assert!(loads[measured..].iter().all(Option::is_none));
        by(&mut app, "").unwrap();
        assert_eq!(shown_mods(&app), headed);
        assert!(by(&mut app, "colour").is_err());
    }

    #[test]
    fn mods_are_not_moved_by_hand_while_shown_by_a_column() {
        let mut app = App::demo();
        let order = app.mods.list(Side::Active).to_vec();
        by(&mut app, "name").unwrap();
        let name = |app: &App, at: usize| app.mods.get(order[at]).unwrap().name.clone();
        let (second, first) = (name(&app, 1), name(&app, 0));
        assert!(
            app.apply(&Action::Nudge {
                name: second.clone(),
                by: -1
            })
            .is_err()
        );
        assert!(
            app.apply(&Action::MoveBefore {
                name: second,
                before: first
            })
            .is_err()
        );
        assert_eq!(app.mods.list(Side::Active), order);
    }

    #[test]
    fn headings_go_round_and_load_starts_with_the_slowest() {
        let load = SortKey::Load;
        assert_eq!(pressed(None, load), Some((load, true)));
        assert_eq!(pressed(Some((load, true)), load), Some((load, false)));
        assert_eq!(pressed(Some((load, false)), load), None);
        let name = SortKey::Name;
        assert_eq!(pressed(Some((load, true)), name), Some((name, false)));
    }

    #[test]
    fn narrow_lists_shrink_columns_before_leaving_any_out() {
        use ModColumn::*;
        let all = ModColumn::ALL;
        let none = BTreeMap::new();
        assert_eq!(fit(&all, &none, 0.0, Side::Active).dropped, []);
        assert_eq!(fit(&all, &none, 1400.0, Side::Active).dropped, []);
        let narrow = fit(
            &[Author, Load, Updated, Dependencies],
            &none,
            520.0,
            Side::Active,
        );
        assert_eq!(narrow.dropped, []);
        let updated = narrow.shown.iter().find(|c| c.0 == Updated).unwrap();
        assert!(updated.1.unwrap() < 96.0, "{narrow:?}");
        let tiny = fit(&all, &none, 420.0, Side::Active);
        assert!(tiny.dropped.starts_with(&[Activated, Downloaded]));
        let used: f32 = tiny
            .shown
            .iter()
            .map(|&(c, w)| w.unwrap_or(width_of(c).1) + GAP)
            .sum();
        assert!(used <= 420.0 - ACTIVE_FIXED - NAME_KEEP + 0.5, "{tiny:?}");
    }

    #[test]
    fn column_choices_are_actions_and_new_ones_start_hidden() {
        use ModColumn::*;
        let mut app = App::demo();
        let prefs = &app.settings.prefs;
        assert_eq!(prefs.shown_columns(), [Author, Version, Load, Dependencies]);
        app.apply(&Action::ModColumn {
            column: Size,
            on: true,
        })
        .unwrap();
        assert!(app.settings.prefs.shows_column(Size));
        app.apply(&Action::ModColumnWidth {
            column: Size,
            width: Some(2),
        })
        .unwrap();
        assert_eq!(app.settings.prefs.column_widths[&Size], 48);
        // A move steps over hidden columns.
        app.apply(&Action::ModColumnMove {
            column: Size,
            by: -1,
        })
        .unwrap();
        assert_eq!(
            app.settings.prefs.shown_columns(),
            [Author, Version, Size, Load, Dependencies]
        );
        app.apply(&Action::ModColumnsReset).unwrap();
        assert!(app.settings.prefs.column_widths.is_empty());
        assert_eq!(app.settings.prefs.shown_columns()[2], Load);
    }

    #[test]
    fn a_folder_is_added_up_and_load_times_read_from_the_games_report() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("mod");
        std::fs::create_dir_all(folder.join("Textures")).unwrap();
        std::fs::write(folder.join("a.xml"), [0u8; 100]).unwrap();
        std::fs::write(folder.join("Textures/b.png"), [0u8; 23]).unwrap();
        std::fs::write(
            temp.path().join("StartupImpactData.xml"),
            "<a><loadingTime>900</loadingTime><mods><li><modPackageId>Made.Up</modPackageId>\
             <totalImpact>42</totalImpact></li></mods></a>",
        )
        .unwrap();
        let found = std::cell::RefCell::new(Vec::new());
        measure(
            Some(temp.path().to_owned()),
            None,
            vec![folder.clone()],
            |f| {
                found.borrow_mut().push(f);
                true
            },
        );
        let found = found.into_inner();
        assert!(matches!(&found[0], Found::Loads(l) if l.of("made.up") == Some(42.0)));
        assert!(matches!(&found[1], Found::Sizes(s) if s[0] == (folder, 123)));
    }
}
