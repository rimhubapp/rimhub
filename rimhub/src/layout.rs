//! Where each panel sits: a `DockLayout<Panel>` (a binary split tree) the user rearranges by
//! dragging a panel's title bar onto another panel's edge or centre, or onto the window's edge.
//! Panels missing from the tree are closed and wait in the toolbar's tray.
//!
//! The tree is plain serde data, so the same JSON a user's layout is kept in can be written by
//! hand, by a script, or by an agent (`--layout <file>`), and is printed by `--describe`.

use rimstack_core::base::translate::named;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rune_kit::shell::{DockAxis, DockLayout, DockNode};
use serde::{Deserialize, Serialize};

use crate::prefs::{ModColumn, ModRows, Nav, Prefs};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Panel {
    Inactive,
    Active,
    Details,
    Swipe,
    Overview,
    /// Sort's preview: opens on its own when a sort is on show.
    Sort,
    /// Load orders kept under a name.
    Lists,
    Downloads,
    /// Theme, text size, motion and About: the Settings tab, opened by the toolbar's gear.
    Settings,
    /// The game's log: errors grouped, the whole log.
    Logs,
    /// The game's saves, each compared with the load order.
    Saves,
    /// Playtime and colony facts per world, read from the saves; the mods they used.
    Stats,
    /// Find in files: text searched for across mods' files.
    Find,
    /// The Workshop browser: search the Steam Workshop and queue downloads.
    Workshop,
    /// The hub: what changed in the player's mods, as one feed.
    Hub,
    /// Textures: conflicts between mods side by side, and DDS files.
    Textures,
    /// The game's mod settings files, and the editor: the Mod settings screen.
    #[serde(rename = "mod_settings")]
    ModSettings,
    /// Pictures of the colony as the player plays (Progress Renderer), and a video from them.
    Timelapse,
    /// The questions after a game: did these mods work? Opens with "Yes" on the banner.
    Survey,
    /// The answers page: mark active mods worked or didn't work, review and send.
    Answers,
    /// The AI assistant: asks about a crash, a log line or the load order; proposals only.
    Assistant,
}

impl Panel {
    pub const ALL: [Panel; 21] = [
        Panel::Inactive,
        Panel::Active,
        Panel::Details,
        Panel::Swipe,
        Panel::Overview,
        Panel::Sort,
        Panel::Lists,
        Panel::Downloads,
        Panel::Settings,
        Panel::Logs,
        Panel::Saves,
        Panel::Stats,
        Panel::Find,
        Panel::Workshop,
        Panel::Hub,
        Panel::Textures,
        Panel::ModSettings,
        Panel::Timelapse,
        Panel::Survey,
        Panel::Answers,
        Panel::Assistant,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Panel::Workshop => named("Workshop"),
            Panel::Hub => named("Hub"),
            Panel::Inactive => named("Inactive mods"),
            Panel::Active => named("Load order"),
            Panel::Details => named("Details"),
            Panel::Swipe => named("Mod Swipe"),
            Panel::Overview => named("Overview"),
            Panel::Sort => named("Sort preview"),
            Panel::Lists => named("Lists"),
            Panel::Downloads => named("Downloads"),
            Panel::Settings => named("Settings"),
            Panel::Logs => named("Logs"),
            Panel::Saves => named("Saves"),
            Panel::Stats => named("Stats"),
            Panel::Find => named("Find in files"),
            Panel::Textures => named("Textures"),
            Panel::ModSettings => named("Mod config"),
            Panel::Timelapse => named("Timelapse"),
            Panel::Survey => named("Did it work?"),
            Panel::Answers => named("Mod answers"),
            Panel::Assistant => named("Assistant"),
        }
    }

    /// The element key stem: `panel-<key>` is the panel, `panel-<key>-grip` its title bar.
    pub fn key(self) -> &'static str {
        match self {
            Panel::Inactive => "inactive",
            Panel::Active => "active",
            Panel::Details => "details",
            Panel::Swipe => "swipe",
            Panel::Overview => "overview",
            Panel::Sort => "sort",
            Panel::Lists => "lists",
            Panel::Downloads => "downloads",
            Panel::Settings => "settings",
            Panel::Logs => "logs",
            Panel::Saves => "saves",
            Panel::Stats => "stats",
            Panel::Find => "find",
            Panel::Workshop => "workshop",
            Panel::Hub => "hub",
            Panel::Textures => "textures",
            Panel::ModSettings => "mod-settings",
            Panel::Timelapse => "timelapse",
            Panel::Survey => "survey",
            Panel::Answers => "answers",
            Panel::Assistant => "assistant",
        }
    }

    pub fn from_key(key: &str) -> Option<Panel> {
        Panel::ALL.into_iter().find(|p| p.key() == key)
    }

    pub fn blurb(self) -> &'static str {
        match self {
            Panel::Inactive => named("Installed mods that are not in the load order, by category."),
            Panel::Active => {
                named("The load order. Drag a mod to move it; drop one from Inactive to add it.")
            }
            Panel::Details => named("The selected mod."),
            Panel::Swipe => named("Review inactive mods one at a time: Left skips, Right adds."),
            Panel::Overview => named("Counts per category and what needs a look."),
            Panel::Sort => named(
                "Every move Sort would make, with its reason. Nothing changes until you keep it.",
            ),
            Panel::Lists => named(
                "Load orders kept under a name: load one, or share it as text RimStack and RimSort read.",
            ),
            Panel::Downloads => named(
                "Paste Workshop links, collections or Git links; see what they are, then download them.",
            ),
            Panel::Settings => named("Theme, text size, motion, and about RimHub."),
            Panel::Logs => {
                named("The game's log: its errors grouped, the mod each points at, the whole log.")
            }
            Panel::Saves => named(
                "The game's saves: which mods each used, and what's missing or different now.",
            ),
            Panel::Stats => named(
                "Hours and facts per world, read from the saves, and the mods no save has used.",
            ),
            Panel::Find => named(
                "Text searched for in mods' files: every match by mod and file, with the lines around it.",
            ),
            Panel::Workshop => named(
                "The Steam Workshop searched: open an item, queue it and what it needs on Downloads.",
            ),
            Panel::Hub => named(
                "What changed in your mods: version bumps, new requirements and more, newest first.",
            ),
            Panel::Textures => {
                named("Textures two mods both ship, side by side, and each mod's DDS files.")
            }
            Panel::ModSettings => named(
                "Every mod's saved settings file, and the editor for the ones of mods that are on.",
            ),
            Panel::Timelapse => {
                named("Pictures of your colony as you play, and a video when you're done.")
            }
            Panel::Survey => {
                named("Say which mods worked in your last game. Nothing is sent from here.")
            }
            Panel::Answers => named(
                "Mark which active mods worked or didn't work, review and send answers at any time.",
            ),
            Panel::Assistant => named(
                "Ask about a crash, a log line or your load order. It can only propose changes; you approve them.",
            ),
        }
    }
}

/// The payload a panel's title bar carries while it is dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelDrag(pub Panel);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    /// RimStack's workflow: inactive mods | the load order, widest | one full-height inspector.
    /// Scripts written for the old Classic and Review layouts land here too.
    #[serde(alias = "classic", alias = "review")]
    Workbench,
    /// Just the load order and the inspector, for small windows and long reorder sessions.
    Focus,
    /// The inspector on the left, the load order beside it and Inactive on the far right: the
    /// Workbench seen in a mirror.
    Mirrored,
    /// A RimPy-style arrangement: mod info on the left, Inactive and Active side by side.
    #[serde(rename = "rimpy")]
    RimPy,
    /// A RimSort-style arrangement: mod info on the left, Inactive, Active, and the actions
    /// (Overview) down the right-hand side.
    #[serde(rename = "rimsort")]
    RimSort,
}

impl Preset {
    pub const ALL: [Preset; 5] = [
        Preset::Workbench,
        Preset::RimPy,
        Preset::RimSort,
        Preset::Focus,
        Preset::Mirrored,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Preset::Workbench => named("RimStack"),
            Preset::RimPy => named("RimPy-style"),
            Preset::RimSort => named("RimSort-style"),
            Preset::Focus => named("Focus"),
            Preset::Mirrored => named("Mirrored"),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Preset::Workbench => "workbench",
            Preset::Focus => "focus",
            Preset::Mirrored => "mirrored",
            Preset::RimPy => "rimpy",
            Preset::RimSort => "rimsort",
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            Preset::Workbench => {
                named("Inactive mods, the load order and the inspector side by side")
            }
            Preset::Focus => named("The load order and the inspector, nothing else"),
            Preset::Mirrored => named("The inspector on the left, the load order, then Inactive"),
            Preset::RimPy => named("Mod info on the left; Inactive and Active side by side"),
            Preset::RimSort => {
                named("Mod info on the left, then Inactive and Active, with actions down the side")
            }
        }
    }

    pub fn layout(self) -> DockLayout<Panel> {
        use Panel::*;
        let root = match self {
            // The load order is what's being edited, so it gets the most room; the inspector
            // keeps enough for a description to read as prose.
            Preset::Workbench => h(0.26, leaf(Inactive), h(0.6, leaf(Active), leaf(Details))),
            Preset::Focus => h(0.64, leaf(Active), leaf(Details)),
            Preset::Mirrored => h(0.28, leaf(Details), h(0.6, leaf(Active), leaf(Inactive))),
            Preset::RimPy => h(0.3, leaf(Details), h(0.5, leaf(Inactive), leaf(Active))),
            Preset::RimSort => h(
                0.26,
                leaf(Details),
                h(0.8, h(0.42, leaf(Inactive), leaf(Active)), leaf(Overview)),
            ),
        };
        DockLayout::from_root(Some(root))
    }

    /// Where the screens are listed with this arrangement.
    pub fn nav(self) -> Nav {
        match self {
            Preset::Workbench | Preset::Mirrored => Nav::Rail,
            // Tabs keep the most width for the panels.
            Preset::RimPy | Preset::RimSort | Preset::Focus => Nav::Tabs,
        }
    }

    /// How tall the mod rows are with this arrangement.
    pub fn rows(self) -> ModRows {
        match self {
            Preset::RimPy | Preset::Mirrored => ModRows::Comfortable,
            Preset::Workbench | Preset::RimSort | Preset::Focus => ModRows::Compact,
        }
    }

    /// The load order's optional columns shown with this arrangement.
    pub fn columns(self) -> Vec<ModColumn> {
        use ModColumn::*;
        match self {
            Preset::Workbench | Preset::Mirrored => ModColumn::ALL
                .into_iter()
                .filter(|c| !c.starts_hidden())
                .collect(),
            Preset::RimPy => vec![Author, Version, Dependencies],
            Preset::RimSort => vec![Author, Version, Load, Updated, Size],
            Preset::Focus => vec![Load],
        }
    }

    pub fn matches_options(self, prefs: &Prefs) -> bool {
        let shown = self.columns();
        prefs.nav == self.nav()
            && prefs.mod_rows == self.rows()
            && ModColumn::ALL
                .into_iter()
                .all(|column| prefs.shows_column(column) == shown.contains(&column))
    }
}

fn leaf(p: Panel) -> DockNode<Panel> {
    DockNode::Leaf(p)
}

fn h(ratio: f32, first: DockNode<Panel>, second: DockNode<Panel>) -> DockNode<Panel> {
    DockNode::Split {
        axis: DockAxis::Horizontal,
        ratio,
        first: Box::new(first),
        second: Box::new(second),
    }
}

/// The tabs along the top. Each keeps its own dockable layout, so Downloads and Lists get room of
/// their own instead of crowding the mods; any panel can still be opened on any tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Screen {
    Mods,
    Downloads,
    Lists,
    Logs,
    Saves,
    /// Playtime and colony facts per world, from the saves.
    Stats,
    /// Find in files: not the top bar's Search (Ctrl+K), which finds commands and mods by name.
    Find,
    /// The Workshop browser.
    Workshop,
    /// What changed in the player's mods.
    Hub,
    /// Conflicting textures side by side, and DDS files.
    Textures,
    /// Every mod's saved settings file, and the editor for the ones of mods that are on.
    #[serde(rename = "mod_settings")]
    ModSettings,
    /// Pictures of the colony as the player plays, and a video made from them.
    Timelapse,
    /// The answers page: mark mods at any time and send answers when reviewed.
    Answers,
    /// Opened by the toolbar's gear rather than a tab of its own.
    Settings,
}

impl Screen {
    pub const ALL: [Screen; 14] = [
        Screen::Mods,
        Screen::Hub,
        Screen::Downloads,
        Screen::Lists,
        Screen::Logs,
        Screen::Saves,
        Screen::Stats,
        Screen::Find,
        Screen::Workshop,
        Screen::Textures,
        Screen::ModSettings,
        Screen::Timelapse,
        Screen::Answers,
        Screen::Settings,
    ];
    /// The tabs drawn in the toolbar, in order; Ctrl+Tab steps through these.
    pub const TABS: [Screen; 12] = [
        Screen::Mods,
        Screen::Hub,
        Screen::Downloads,
        Screen::Lists,
        Screen::Logs,
        Screen::Saves,
        Screen::Stats,
        Screen::Find,
        Screen::Workshop,
        Screen::Textures,
        Screen::ModSettings,
        Screen::Timelapse,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Screen::Workshop => named("Workshop"),
            Screen::Hub => named("Hub"),
            Screen::Mods => named("Mods"),
            Screen::Downloads => named("Downloads"),
            Screen::Lists => named("Lists"),
            Screen::Logs => named("Logs"),
            Screen::Saves => named("Saves"),
            Screen::Stats => named("Stats"),
            Screen::Find => named("Find in files"),
            Screen::Textures => named("Textures"),
            Screen::ModSettings => named("Mod config"),
            Screen::Timelapse => named("Timelapse"),
            Screen::Answers => named("Mod answers"),
            Screen::Settings => named("Settings"),
        }
    }

    /// The element key stem: `tab-<key>` is its tab.
    pub fn key(self) -> &'static str {
        match self {
            Screen::Mods => "mods",
            Screen::Downloads => "downloads",
            Screen::Lists => "lists",
            Screen::Logs => "logs",
            Screen::Saves => "saves",
            Screen::Stats => "stats",
            Screen::Find => "find",
            Screen::Workshop => "workshop",
            Screen::Hub => "hub",
            Screen::Textures => "textures",
            Screen::ModSettings => "mod-settings",
            Screen::Timelapse => "timelapse",
            Screen::Answers => "answers",
            Screen::Settings => "settings",
        }
    }

    /// What the tab shows until the player rearranges it.
    pub fn default_layout(self) -> DockLayout<Panel> {
        use Panel::*;
        let root = match self {
            Screen::Mods => return Preset::Workbench.layout(),
            // A screen of its own: the paste box and the queue, nothing about the mods.
            Screen::Downloads => return DockLayout::single(Downloads),
            // Lists beside the load order they load into.
            Screen::Lists => h(0.42, leaf(Lists), leaf(Active)),
            // A big log wants the whole width.
            Screen::Logs => return DockLayout::single(Logs),
            // The list of saves and the selected one's comparison, side by side in one panel.
            Screen::Saves => return DockLayout::single(Saves),
            Screen::Stats => return DockLayout::single(Stats),
            Screen::Find => return DockLayout::single(Find),
            Screen::Workshop => return DockLayout::single(Workshop),
            Screen::Hub => return DockLayout::single(Hub),
            Screen::Textures => return DockLayout::single(Textures),
            Screen::ModSettings => return DockLayout::single(ModSettings),
            Screen::Timelapse => return DockLayout::single(Timelapse),
            Screen::Answers => return DockLayout::single(Answers),
            Screen::Settings => return DockLayout::single(Settings),
        };
        DockLayout::from_root(Some(root))
    }
}

impl Panel {
    /// The tab a panel belongs on: where its tray chip shows when it's closed, and where
    /// "go to" takes you.
    pub fn home(self) -> Screen {
        match self {
            Panel::Downloads => Screen::Downloads,
            Panel::Lists => Screen::Lists,
            Panel::Settings => Screen::Settings,
            Panel::Logs => Screen::Logs,
            Panel::Saves => Screen::Saves,
            Panel::Stats => Screen::Stats,
            Panel::Find => Screen::Find,
            Panel::Workshop => Screen::Workshop,
            Panel::Hub => Screen::Hub,
            Panel::Textures => Screen::Textures,
            Panel::ModSettings => Screen::ModSettings,
            Panel::Timelapse => Screen::Timelapse,
            Panel::Answers => Screen::Answers,
            _ => Screen::Mods,
        }
    }
}

/// Panels of `screen` not in its layout, in the order the tray shows them. Sort's preview isn't
/// one: it opens and closes with a sort.
pub fn closed_on(layout: &DockLayout<Panel>, screen: Screen) -> Vec<Panel> {
    Panel::ALL
        .into_iter()
        .filter(|p| {
            // The assistant sits beside Mods or Logs.
            !matches!(
                p,
                Panel::Sort | Panel::Survey | Panel::Settings | Panel::Answers
            ) && (p.home() == screen || (*p == Panel::Assistant && screen == Screen::Logs))
                && !layout.contains(p)
        })
        .collect()
}

/// The Mods tab's closed panels.
#[cfg(test)]
pub fn closed(layout: &DockLayout<Panel>) -> Vec<Panel> {
    closed_on(layout, Screen::Mods)
}

/// Every tab's layout and which tab is showing: what `layout.json` keeps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub screen: Screen,
    pub screens: BTreeMap<Screen, DockLayout<Panel>>,
    /// The Hub's filters. Only `layout.json` carries them (`App::layout_changed` adds them):
    /// setups and shared codes are about where panels sit, not what the player filtered. A
    /// value this build can't read is dropped, not the whole layout with it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_filters"
    )]
    pub hub: Option<crate::hub::view::Filters>,
}

fn lenient_filters<'de, D: serde::Deserializer<'de>>(
    from: D,
) -> Result<Option<crate::hub::view::Filters>, D::Error> {
    let value = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(value).ok().flatten())
}

/// A kept workspace, or a layout from before there were tabs (it becomes the Mods tab's).
pub fn parse_workspace(json: &str) -> Result<Workspace, String> {
    if let Ok(mut w) = serde_json::from_str::<Workspace>(json) {
        w.screens.values_mut().for_each(DockLayout::sanitize);
        w.screens.retain(|_, l| !l.is_empty());
        return Ok(w);
    }
    let mods = parse(json)?;
    Ok(Workspace {
        screen: Screen::Mods,
        screens: BTreeMap::from([(Screen::Mods, mods)]),
        hub: None,
    })
}

pub fn load_workspace(path: &Path) -> Option<Workspace> {
    parse_workspace(&std::fs::read_to_string(path).ok()?).ok()
}

/// Kept in the app's own config folder; the variable `brand::LAYOUT_ENV` names another.
pub fn default_path() -> Option<PathBuf> {
    if let Some(given) = std::env::var_os(crate::brand::LAYOUT_ENV) {
        return Some(PathBuf::from(given));
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join(crate::brand::FOLDER).join("layout.json"))
}

pub fn parse(json: &str) -> Result<DockLayout<Panel>, String> {
    let mut layout: DockLayout<Panel> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    layout.sanitize();
    Ok(layout)
}

#[cfg(test)]
pub fn to_json(layout: &DockLayout<Panel>) -> String {
    serde_json::to_string_pretty(layout).unwrap_or_default()
}

/// Written off the UI thread by one writer that waits for changes to settle: a divider drag
/// sends a layout every frame, and only the last one reaches the disk (or antivirus).
pub fn save_in_background(path: PathBuf, workspace: &Workspace) {
    write_in_background(
        path,
        serde_json::to_string_pretty(workspace).unwrap_or_default(),
    );
}

#[derive(Serialize, Deserialize)]
struct KeptPlacement {
    position: (i32, i32),
    size: (u32, u32),
    scale: f64,
    maximized: bool,
}

pub fn load_placement(layout: &Path) -> Option<rune::WindowPlacement> {
    let saved: KeptPlacement =
        serde_json::from_slice(&std::fs::read(layout.with_extension("window.json")).ok()?).ok()?;
    if saved.size.0 == 0 || saved.size.1 == 0 || saved.scale <= 0.0 || !saved.scale.is_finite() {
        return None;
    }
    Some(rune::WindowPlacement {
        position: saved.position,
        content_size: saved.size,
        scale: saved.scale,
        maximized: saved.maximized,
        ..Default::default()
    })
}

pub fn save_placement(layout: &Path, placement: rune::WindowPlacement) {
    if placement.minimized || placement.full_screen {
        return;
    }
    let (position, size) = match placement.restore {
        Some(frame) => frame,
        None if placement.maximized => return,
        None => (placement.position, placement.content_size),
    };
    if size.0 == 0 || size.1 == 0 {
        return;
    }
    let saved = KeptPlacement {
        position,
        size,
        scale: placement.scale,
        maximized: placement.maximized,
    };
    if let Ok(json) = serde_json::to_string(&saved) {
        write_in_background(layout.with_extension("window.json"), json);
    }
}

fn write_in_background(path: PathBuf, json: String) {
    use std::sync::OnceLock;
    use std::sync::mpsc::{Sender, channel};
    use std::time::Duration;
    static WRITER: OnceLock<std::sync::Mutex<Sender<(PathBuf, String)>>> = OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let (tx, rx) = channel::<(PathBuf, String)>();
        std::thread::spawn(move || {
            while let Ok(first) = rx.recv() {
                let mut latest = BTreeMap::from([first]);
                while let Ok((path, json)) = rx.recv_timeout(Duration::from_millis(400)) {
                    latest.insert(path, json);
                }
                for (path, json) in latest {
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let partial = path.with_extension("json.partial");
                    if std::fs::write(&partial, json).is_ok() {
                        let _ = std::fs::rename(&partial, &path);
                    }
                }
            }
        });
        std::sync::Mutex::new(tx)
    });
    if let Ok(tx) = writer.lock() {
        let _ = tx.send((path, json));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_round_trip_through_json_and_close_the_rest() {
        for preset in Preset::ALL {
            let layout = preset.layout();
            assert_eq!(parse(&to_json(&layout)).unwrap(), layout);
            let open = layout.panes().len();
            assert_eq!(
                open + closed(&layout).len(),
                Panel::ALL
                    .iter()
                    .filter(
                        |p| p.home() == Screen::Mods && !matches!(**p, Panel::Sort | Panel::Survey)
                    )
                    .count(),
                "all but Sort's preview, Settings and the other tabs' panels"
            );
        }
        assert_eq!(
            closed(&Preset::Workbench.layout()),
            vec![Panel::Swipe, Panel::Overview, Panel::Assistant]
        );
    }

    #[test]
    fn every_tab_round_trips_and_an_old_single_layout_becomes_the_mods_tab() {
        let screens = Screen::ALL
            .iter()
            .map(|s| (*s, s.default_layout()))
            .collect();
        let w = Workspace {
            screen: Screen::Lists,
            screens,
            hub: Some(crate::hub::view::Filters {
                unread_only: true,
                ..Default::default()
            }),
        };
        let json = serde_json::to_string(&w).unwrap();
        assert_eq!(parse_workspace(&json).unwrap(), w);
        // A filter this build can't read costs the filters, not the layout.
        let mut value = serde_json::to_value(&w).unwrap();
        value["hub"] = serde_json::json!({"sources": ["bogus"], "since": {"days": "x"}});
        let lenient = parse_workspace(&value.to_string()).unwrap();
        assert_eq!(
            (lenient.hub, lenient.screens.len()),
            (None, w.screens.len())
        );
        assert_eq!(lenient.screen, Screen::Lists);
        let old = parse_workspace(&to_json(&Preset::Focus.layout())).unwrap();
        assert_eq!(old.screen, Screen::Mods);
        assert_eq!(old.screens[&Screen::Mods], Preset::Focus.layout());
        for screen in Screen::ALL {
            assert!(
                closed_on(&screen.default_layout(), screen)
                    .iter()
                    .all(|p| p.home() == screen || *p == Panel::Assistant)
            );
        }
    }

    #[test]
    fn hand_written_json_is_accepted_and_sanitized() {
        let json = r#"{"root":{"Split":{"axis":"Horizontal","ratio":7.0,
            "first":{"Leaf":"active"},"second":{"Leaf":"active"}}}}"#;
        let layout = parse(json).unwrap();
        assert_eq!(
            layout.panes(),
            vec![&Panel::Active],
            "the duplicate leaf is pruned"
        );
    }

    #[test]
    fn window_placement_round_trips_uses_restore_bounds_and_skips_transient_states() {
        let dir = tempfile::tempdir().unwrap();
        let layout = dir.path().join("layout.json");
        let file = layout.with_extension("window.json");

        // Minimized, full-screen, zero-sized, or maximized-without-restore placements are ignored.
        save_placement(
            &layout,
            rune::WindowPlacement {
                minimized: true,
                content_size: (1280, 800),
                scale: 1.0,
                ..Default::default()
            },
        );
        save_placement(
            &layout,
            rune::WindowPlacement {
                maximized: true,
                restore: None,
                content_size: (1920, 1080),
                scale: 1.0,
                ..Default::default()
            },
        );
        std::fs::write(
            &file,
            serde_json::to_vec(&KeptPlacement {
                position: (120, 80),
                size: (1440, 900),
                scale: 1.25,
                maximized: true,
            })
            .unwrap(),
        )
        .unwrap();
        let loaded = load_placement(&layout).unwrap();
        assert_eq!(loaded.position, (120, 80));
        assert_eq!(loaded.content_size, (1440, 900));
        assert_eq!(loaded.scale, 1.25);
        assert!(loaded.maximized);

        // Corrupt or non-positive sizes/scales fall back cleanly to None.
        std::fs::write(
            &file,
            r#"{"position":[0,0],"size":[0,900],"scale":1.0,"maximized":false}"#,
        )
        .unwrap();
        assert!(load_placement(&layout).is_none());
        std::fs::write(
            &file,
            r#"{"position":[0,0],"size":[1280,800],"scale":0.0,"maximized":false}"#,
        )
        .unwrap();
        assert!(load_placement(&layout).is_none());
    }
}
