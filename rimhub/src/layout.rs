//! Where each panel sits: a `DockLayout<Panel>` (a binary split tree) the user rearranges by
//! dragging a panel's title bar onto another panel's edge or centre, or onto the window's edge.
//! Panels missing from the tree are closed and wait in the toolbar's tray.
//!
//! The tree is plain serde data, so the same JSON a user's layout is kept in can be written by
//! hand, by a script, or by an agent (`--layout <file>`), and is printed by `--describe`.

use std::path::{Path, PathBuf};

use rune_kit::shell::{DockAxis, DockLayout, DockNode};
use serde::{Deserialize, Serialize};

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
}

impl Panel {
    pub const ALL: [Panel; 8] = [
        Panel::Inactive,
        Panel::Active,
        Panel::Details,
        Panel::Swipe,
        Panel::Overview,
        Panel::Sort,
        Panel::Lists,
        Panel::Downloads,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Panel::Inactive => "Inactive mods",
            Panel::Active => "Load order",
            Panel::Details => "Details",
            Panel::Swipe => "Mod Swipe",
            Panel::Overview => "Overview",
            Panel::Sort => "Sort preview",
            Panel::Lists => "Lists",
            Panel::Downloads => "Downloads",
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
        }
    }

    pub fn from_key(key: &str) -> Option<Panel> {
        Panel::ALL.into_iter().find(|p| p.key() == key)
    }

    pub fn blurb(self) -> &'static str {
        match self {
            Panel::Inactive => "Installed mods that are not in the load order, by category.",
            Panel::Active => {
                "The load order. Drag a mod to move it; drop one from Inactive to add it."
            }
            Panel::Details => "The selected mod.",
            Panel::Swipe => "Review inactive mods one at a time: Left skips, Right adds.",
            Panel::Overview => "Counts per category and what needs a look.",
            Panel::Sort => {
                "Every move Sort would make, with its reason. Nothing changes until you keep it."
            }
            Panel::Lists => {
                "Load orders kept under a name: load one, or share it as text RimStack and RimSort read."
            }
            Panel::Downloads => {
                "Paste Workshop links, collections or Git links; see what they are, then download them."
            }
        }
    }
}

/// The payload a panel's title bar carries while it is dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelDrag(pub Panel);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    Classic,
    /// Details on the left, the inactive list in the middle, the load order on the right.
    Mirrored,
    Review,
    Focus,
}

impl Preset {
    pub const ALL: [Preset; 4] = [
        Preset::Classic,
        Preset::Mirrored,
        Preset::Review,
        Preset::Focus,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Preset::Classic => "Classic",
            Preset::Mirrored => "Mirrored",
            Preset::Review => "Review",
            Preset::Focus => "Focus",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Preset::Classic => "classic",
            Preset::Mirrored => "mirrored",
            Preset::Review => "review",
            Preset::Focus => "focus",
        }
    }

    pub fn layout(self) -> DockLayout<Panel> {
        use Panel::*;
        let root = match self {
            // RimStack's own: inactive | load order | details over the overview.
            Preset::Classic => h(
                0.26,
                leaf(Inactive),
                h(0.56, leaf(Active), v(0.64, leaf(Details), leaf(Overview))),
            ),
            Preset::Mirrored => h(0.28, leaf(Details), h(0.45, leaf(Inactive), leaf(Active))),
            // Swiping through what is installed beside the load order it feeds.
            Preset::Review => h(0.42, v(0.62, leaf(Swipe), leaf(Details)), leaf(Active)),
            // Just the load order and what is selected in it.
            Preset::Focus => h(0.62, leaf(Active), leaf(Details)),
        };
        DockLayout::from_root(Some(root))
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

fn v(ratio: f32, first: DockNode<Panel>, second: DockNode<Panel>) -> DockNode<Panel> {
    DockNode::Split {
        axis: DockAxis::Vertical,
        ratio,
        first: Box::new(first),
        second: Box::new(second),
    }
}

/// Panels not in the layout, in the order the tray shows them. Sort's preview isn't one: it
/// opens and closes with a sort.
pub fn closed(layout: &DockLayout<Panel>) -> Vec<Panel> {
    Panel::ALL
        .into_iter()
        .filter(|p| *p != Panel::Sort && !layout.contains(p))
        .collect()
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

pub fn load(path: &Path) -> Option<DockLayout<Panel>> {
    let json = std::fs::read_to_string(path).ok()?;
    parse(&json).ok().filter(|l| !l.is_empty())
}

pub fn to_json(layout: &DockLayout<Panel>) -> String {
    serde_json::to_string_pretty(layout).unwrap_or_default()
}

/// Written off the UI thread by one writer that waits for changes to settle: a divider drag
/// sends a layout every frame, and only the last one reaches the disk (or antivirus).
pub fn save_in_background(path: PathBuf, layout: &DockLayout<Panel>) {
    use std::sync::OnceLock;
    use std::sync::mpsc::{Sender, channel};
    use std::time::Duration;
    static WRITER: OnceLock<std::sync::Mutex<Sender<(PathBuf, String)>>> = OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let (tx, rx) = channel::<(PathBuf, String)>();
        std::thread::spawn(move || {
            while let Ok(mut latest) = rx.recv() {
                while let Ok(newer) = rx.recv_timeout(Duration::from_millis(400)) {
                    latest = newer;
                }
                let (path, json) = latest;
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let partial = path.with_extension("json.partial");
                if std::fs::write(&partial, json).is_ok() {
                    let _ = std::fs::rename(&partial, &path);
                }
            }
        });
        std::sync::Mutex::new(tx)
    });
    if let Ok(tx) = writer.lock() {
        let _ = tx.send((path, to_json(layout)));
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
                Panel::ALL.len() - 1,
                "all but Sort's preview"
            );
        }
        assert_eq!(
            closed(&Preset::Classic.layout()),
            vec![Panel::Swipe, Panel::Lists, Panel::Downloads]
        );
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
}
