//! The Saves screen, the Atlas "Colonies" view (`design/Atlas.md`, view 4). The game's saves are
//! grouped by colony, each colony with a real picture as its cover (a recorded timelapse frame,
//! else the save's own picture, else RimHub's landscape). Opening a colony lists its saves in the
//! order they were made. The selected save is compared with the load order on the right: what it
//! needs that's missing (not installed, or not active), what's been added since, whether the order
//! changed, and what using its mod list would change.
//!
//! The logic is in `crate::saves`; this only builds actions. A save's row is one fixed height, so
//! the list is `virtual_rows` and never measures a row it hasn't shown.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::language::tr;
use crate::{tr, tr_n};

use rimstack_core::rimworld::saves::{Compared, Verdict};
use rune::{El, GrowthSpec, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Kit, ScrollBar, TextInput,
};

use super::atlas::{self, Kind, Tone};
use super::{act, lucide};
use crate::app::{Action, App};
use crate::saves::{LISTED, Said, Save};

/// One save's row: a fixed height, so the list can be virtual.
pub const ROW: f32 = 72.0;
/// A colony's cover, 16 by 9, and a save's small picture.
const COVER: (f32, f32) = (112.0, 63.0);
const PICTURE: (f32, f32) = (56.0, 32.0);

/// The panel header's count (only shown when Saves shares a screen with other panels).
pub fn count(s: &App) -> Option<String> {
    let n = s.saves.read.as_ref()?.saves.len();
    Some(tr_n!(n, "{} save", "{} saves"))
}

/// A size in megabytes, one decimal.
fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

fn when(modified: u64) -> String {
    if modified == 0 {
        return tr("Unknown date").into();
    }
    let ago = crate::saves::now().saturating_sub(modified);
    let said = crate::language::put(&rimstack_core::base::elapsed::ago(ago));
    let mut chars = said.chars();
    chars
        .next()
        .map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

/// A stable seed for RimHub's landscape from a name.
fn seed(name: &str) -> u32 {
    name.bytes().fold(2_166_136_261_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(16_777_619)
    })
}

/// The colonies on show, each with its key and its saves on show, newest first.
fn colonies(s: &App) -> Vec<(String, Vec<usize>)> {
    let Some(read) = &s.saves.read else {
        return Vec::new();
    };
    let mut out: Vec<(String, Vec<usize>)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for &at in &s.saves.shown {
        let Some(save) = read.saves.get(at) else {
            continue;
        };
        let key = save.group();
        match index.get(&key) {
            Some(&i) => out[i].1.push(at),
            None => {
                index.insert(key.clone(), out.len());
                out.push((key, vec![at]));
            }
        }
    }
    out
}

/// A colony's saves on show, newest first.
fn members_of(s: &App, key: &str) -> Vec<usize> {
    let Some(read) = &s.saves.read else {
        return Vec::new();
    };
    let mut members: Vec<usize> = s
        .saves
        .shown
        .iter()
        .copied()
        .filter(|&at| read.saves.get(at).is_some_and(|save| save.group() == key))
        .collect();
    members
        .sort_by_key(|&at| std::cmp::Reverse(read.saves.get(at).map_or(0, |save| save.modified)));
    members
}

/// The open colony's saves, newest first, when it has any on show.
fn open_colony(s: &App) -> Option<Vec<usize>> {
    let key = s.saves.colony.as_deref()?;
    Some(members_of(s, key)).filter(|members| !members.is_empty())
}

/// A save's place among its colony's saves on show, counted from the oldest: its one-based
/// position and their count.
fn place(s: &App, at: usize) -> Option<(usize, usize)> {
    let key = s.saves.read.as_ref()?.saves.get(at)?.group();
    let members = members_of(s, &key);
    let i = members.iter().position(|&m| m == at)?;
    Some((members.len() - i, members.len()))
}

/// The colony's name as the save's facts give it, else the save's own.
fn colony_name(save: &Save) -> String {
    save.colony_name()
        .map_or_else(|| save.name.clone(), str::to_owned)
}

pub fn body(s: &App, k: &Kit) -> El {
    let Some(read) = &s.saves.read else {
        let body = match s.saves.is_reading() {
            true => atlas::loading("saves-reading", tr("Reading the saves…")),
            false => atlas::empty(
                "saves-empty",
                &lucide::SAVE,
                tr("The saves aren't read yet"),
                "",
                Some(read_button(s, k)),
            ),
        };
        return col()
            .key("saves")
            .w_full()
            .h_full()
            .min_h(0.0)
            .child(header(s, k))
            .child(body);
    };
    if read.saves.is_empty() {
        return col()
            .key("saves")
            .w_full()
            .h_full()
            .min_h(0.0)
            .child(header(s, k))
            .child(atlas::empty(
                "saves-empty",
                &lucide::SAVE,
                tr("No saves yet"),
                tr("RimWorld keeps its saves in the Saves folder beside its settings. Save a game, then read them again."),
                Some(
                    row()
                        .gap(8.0)
                        .flex_wrap()
                        .child(read_button(s, k))
                        .child(folder_button(s, k))
                        .child(backups_button(s, k)),
                ),
            ));
    }
    col()
        .key("saves")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(header(s, k))
        .child(
            row()
                .key("saves-main")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(list(s, k))
                .child(compared(s, k)),
        )
}

fn read_button(s: &App, k: &Kit) -> El {
    Button::new(tr("Read again"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .disabled(s.saves.is_reading())
        .on_press(|s: &mut App| act(s, Action::SavesRead))
        .build(k)
        .key("saves-read")
        .help(tr("Read the game's saves again, after playing"))
}

fn folder_button(s: &App, k: &Kit) -> El {
    let made_up = s.saves.read.as_ref().is_some_and(|r| r.dir.is_none());
    Button::new(tr("Open folder"))
        .icon(&lucide::FOLDER)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .disabled(made_up)
        .on_press(|s: &mut App| act(s, Action::SavesOpenFolder))
        .build(k)
        .key("saves-open-folder")
        .help(match made_up {
            true => tr("Made-up saves have no folder: start with --installed"),
            false => tr("Open the game's saves folder"),
        })
}

fn backups_button(s: &App, k: &Kit) -> El {
    Button::new(tr("Backups folder"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .disabled(s.game.is_none())
        .on_press(|s: &mut App| act(s, Action::SavesOpenBackups))
        .build(k)
        .key("saves-open-backups")
        .help(tr(
            "Copies of saves made before a launch, kept in the backups folder",
        ))
}

/// The page's title, what it holds, and its folder actions.
fn header(s: &App, k: &Kit) -> El {
    let summary = s.saves.read.as_ref().map(|_| {
        let n = s.saves.in_folder();
        let compared = crate::saves::compared(s);
        let versions: Vec<(&str, bool)> = compared
            .iter()
            .map(|c| match c {
                Some(c) => (c.game_version.as_str(), c.other_game),
                None => ("", false),
            })
            .collect();
        let mut said = format!(
            "{} · {}",
            tr_n!(n, "{} save", "{} saves"),
            tr_n!(colonies(s).len(), "{} colony", "{} colonies")
        );
        if let Some(version) = rimstack_core::rimworld::saves::version_all_share(&versions) {
            said += &tr!(" · all from RimWorld {}", version);
        }
        if s.saves.is_reading() {
            said += " · ";
            said += tr("Reading…");
        }
        said
    });
    atlas::header(
        s,
        "saves",
        tr("Colonies"),
        summary,
        vec![read_button(s, k), folder_button(s, k), backups_button(s, k)],
    )
}

/// The colonies on the left, or the open colony's saves, with the filter and folders above.
fn list(s: &App, k: &Kit) -> El {
    let body = match (open_colony(s), s.saves.shown.is_empty()) {
        (_, true) => none_shown(s, k),
        (Some(members), false) => colony_view(s, k, members),
        (None, false) => overview(s, k),
    };
    col()
        .key("saves-list-side")
        .w_frac(0.42)
        .min_w(300.0)
        .max_w(560.0)
        .h_full()
        .min_h(0.0)
        .border_sides([0.0, 1.0, 0.0, 0.0], atlas::t().line)
        .child(toolbar(s, k))
        .child(body)
}

/// Folders (when RimSaves has several) and the filter, in one line that wraps.
fn toolbar(s: &App, k: &Kit) -> El {
    let Some(read) = &s.saves.read else {
        return el();
    };
    let n = s.saves.in_folder();
    let folders = (read.rimsaves && read.folders.len() > 1).then(|| folders(s, k));
    let filter = (n > crate::saves::FILTER_FROM || !s.saves.filter.text.is_empty()).then(|| {
        let mut input = TextInput::new(&s.saves.filter)
            .placeholder(tr("Filter saves"))
            .label(tr("Filter by save or colony"))
            .leading_icon(&rune_kit::glyphs::SEARCH)
            .width(Some(220.0))
            .on_edit(|s: &mut App| &mut s.saves.filter)
            .on_change(|s: &mut App, _: &mut Tx| {
                let text = s.saves.filter.text.clone();
                act(s, Action::SavesFilter { text });
            });
        if !s.saves.filter.text.is_empty() {
            // Rune only draws the ×; emptying the box is ours to do.
            input = input.clear_button().on_action(|s: &mut App, _: &mut Tx| {
                act(
                    s,
                    Action::SavesFilter {
                        text: String::new(),
                    },
                )
            });
        }
        input.build(k).key("saves-filter")
    });
    row()
        .key("saves-header-side")
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(8.0)
        .flex_wrap()
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], atlas::t().line)
        .children(folders)
        .children(filter)
}

/// RimSaves' folders as tabs: All, then each, the one it saves into marked.
fn folders(s: &App, k: &Kit) -> El {
    let _ = k;
    let Some(read) = &s.saves.read else {
        return el();
    };
    let current = read.current_folder.clone().unwrap_or_default();
    let mut all = vec![String::new()];
    all.extend(read.folders.iter().cloned());
    atlas::tabs(
        "saves-folders",
        tr("Save folders"),
        all.into_iter()
            .map(|folder| {
                let on = s.saves.folder == folder;
                let said = match folder.as_str() {
                    "" => tr("All").to_string(),
                    f if f == current => format!("{f} •"),
                    f => f.to_string(),
                };
                let key = if folder.is_empty() {
                    "saves-folder-all".to_string()
                } else {
                    format!("saves-folder-{}", folder.to_lowercase().replace(' ', "-"))
                };
                atlas::tab(&key, said, on).on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::SavesFolder {
                            folder: folder.clone(),
                        },
                    )
                })
            })
            .collect(),
    )
}

fn none_shown(s: &App, k: &Kit) -> El {
    let clear = atlas::button(
        "saves-clear-filter",
        tr("Clear filter"),
        Kind::Secondary,
        None,
    )
    .on_press(|s: &mut App| {
        act(
            s,
            Action::SavesFilter {
                text: String::new(),
            },
        )
    });
    let _ = k;
    col()
        .key("saves-none")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(atlas::empty(
            "saves-none-matching",
            &lucide::SEARCH,
            tr!(
                "No save or colony matches {}",
                format!("{:?}", s.saves.filter.text)
            ),
            tr("Clear the filter to see every save."),
            Some(clear),
        ))
}

/// Every colony on show, with its cover, name and how many saves it has.
fn overview(s: &App, k: &Kit) -> El {
    let Some(read) = &s.saves.read else {
        return el();
    };
    let open = s
        .saves
        .selected
        .and_then(|at| read.saves.get(at))
        .map(Save::group);
    let mut list = col()
        .key("saves-colonies")
        .role("listbox")
        .label(tr("Colonies"))
        .w_full()
        .gap(4.0)
        .px(8.0)
        .py(8.0);
    for (i, (key, members)) in colonies(s).into_iter().enumerate() {
        let Some(newest) = members.first().and_then(|&at| read.saves.get(at)) else {
            continue;
        };
        let file = newest.file.clone();
        let name = colony_name(newest);
        let line = tr_n!(members.len(), "{} save", "{} saves");
        let selected = open.as_deref() == Some(key.as_str());
        list = list.child(
            atlas::item(
                &format!("saves-colony-{i}"),
                format!("{name}, {line}"),
                selected,
            )
            .py(8.0)
            .child(cover(s, newest, &format!("saves-cover-{i}")))
            .child(atlas::item_text(
                name,
                format!("{line} · {}", when(newest.modified)),
            ))
            .on_press(move |s: &mut App| act(s, Action::SavesSelect { name: file.clone() })),
        );
    }
    let _ = k;
    col()
        .key("saves-scroll-colonies")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(list)
        .scroll_bar(k)
}

/// A colony's picture: a timelapse frame of its world (only when the seed matches), else the
/// save's own picture, else RimHub's landscape. Never a made-up picture of a real colony.
fn cover(s: &App, save: &Save, key: &str) -> El {
    let frame = el()
        .w(COVER.0)
        .h(COVER.1)
        .radius(6.0)
        .clip_rounded(6.0)
        .fill(atlas::t().well);
    let picture = cover_path(s, save).and_then(|path| s.images.get(&path, crate::images::THUMB));
    match picture {
        Some(px) => frame.pixels_fit(&px, rune::SurfaceFit::Fill),
        None => frame.child(
            atlas::landscape(key, seed(&save.file), false)
                .w_full()
                .h_full(),
        ),
    }
}

/// The real picture a save's cover shows: the newest recorded frame of its world, or the save's.
fn cover_path(s: &App, save: &Save) -> Option<std::path::PathBuf> {
    let keep = s.timelapse.keep_reloaded;
    let recorded = save.seed().is_some().then(|| {
        crate::saves::recordings(s, save)
            .find_map(|c| c.shown(keep).last().map(|f| c.folder.join(&f.file)))
    });
    recorded.flatten().or_else(|| save.preview.clone())
}

/// The open colony: its name, its saves newest first (each a fixed-height row), and a way back.
fn colony_view(s: &App, k: &Kit, members: Vec<usize>) -> El {
    let Some(read) = &s.saves.read else {
        return el();
    };
    let title = members
        .first()
        .and_then(|&at| read.saves.get(at))
        .map(colony_name)
        .unwrap_or_default();
    let n = members.len();
    let head = col()
        .w_full()
        .gap(4.0)
        .px(12.0)
        .pt(10.0)
        .pb(6.0)
        .child(
            atlas::button(
                "saves-overview",
                tr("All colonies"),
                Kind::Quiet,
                Some(&lucide::ARROW_LEFT),
            )
            .on_press(|s: &mut App| act(s, Action::SavesOverview)),
        )
        .child(atlas::heading("saves-colony-title", title))
        .child(atlas::meta(tr_n!(
            n,
            "{} save, newest first",
            "{} saves, newest first"
        )));
    let keys = members.clone();
    let kit = k.clone();
    let rows = col()
        .key("saves-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((s.saves.revision, s.settings.prefs.language.as_deref()))
        .virtual_rows(
            n,
            ROW,
            move |_: &App, i| {
                let at = keys.get(i).copied().unwrap_or(usize::MAX);
                Cow::Owned(format!("saves-item-{at}"))
            },
            move |s: &App, i| match members.get(i) {
                Some(&at) => save_row(s, at, (n - i, n), &kit),
                None => el().h(ROW),
            },
        );
    col()
        .key("saves-list")
        .role("listbox")
        .label(tr("Saves in this colony"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(head)
        .child(rows)
        .scroll_bar(k)
}

/// The badges a save's row shows, worst first.
fn chips(said: &Said, all_from: bool) -> Vec<(String, BadgeVariant)> {
    let mut chips = Vec::new();
    match said.verdict {
        Some(Verdict::Unreadable) | None => {
            chips.push((tr("Can't be read").into(), BadgeVariant::Danger));
            return chips;
        }
        Some(Verdict::Same) => {
            chips.push((tr("Same mods as now").into(), BadgeVariant::Success));
            return chips;
        }
        _ => {}
    }
    if said.not_installed > 0 {
        chips.push((
            tr!("{} not installed", said.not_installed),
            BadgeVariant::Danger,
        ));
    }
    if said.not_active > 0 {
        chips.push((tr!("{} not active", said.not_active), BadgeVariant::Warning));
    }
    if said.other_game {
        // When every save is from another version, saying so on each one is noise.
        let tone = match all_from {
            true => BadgeVariant::Neutral,
            false => BadgeVariant::Warning,
        };
        chips.push((tr("Other game version").into(), tone));
    }
    if said.added > 0 {
        chips.push((tr!("{} added", said.added), BadgeVariant::Neutral));
    }
    if said.reordered {
        chips.push((tr("Reordered").into(), BadgeVariant::Neutral));
    }
    chips
}

fn about(save: &Save, compared: Option<&Compared>, folder: bool) -> String {
    let mut parts = vec![when(save.modified)];
    if let Some(c) = compared {
        if !c.game_version.is_empty() {
            parts.push(tr!("RimWorld {}", c.game_version));
        }
        parts.push(tr_n!(c.mods, "{} mod", "{} mods"));
    }
    if folder {
        parts.push(save.folder.clone());
    }
    parts.join(" · ")
}

/// One save in its colony: a picture, its name and size, when and with what, and its badges.
/// The whole row selects it.
fn save_row(s: &App, at: usize, place: (usize, usize), k: &Kit) -> El {
    let t = atlas::t();
    let Some(save) = s.saves.get(at) else {
        return el().h(ROW);
    };
    let compared = crate::saves::compared(s);
    let c = compared.get(at).and_then(Option::as_ref);
    let said = Said::of(c);
    let selected = s.saves.selected == Some(at);
    let folder = s.saves.read.as_ref().is_some_and(|r| r.rimsaves) && s.saves.folder.is_empty();
    let all_from = {
        let versions: Vec<(&str, bool)> = compared
            .iter()
            .map(|c| {
                c.as_ref()
                    .map_or(("", false), |c| (&c.game_version, c.other_game))
            })
            .collect();
        rimstack_core::rimworld::saves::version_all_share(&versions).is_some()
    };
    let badges = chips(&said, all_from)
        .into_iter()
        .take(3)
        .fold(row().gap(4.0).center_y().flex_wrap(), |r, (label, v)| {
            r.child(Badge::new(label).variant(v).build(k))
        });
    let subtitle = format!("{}/{} · {}", place.0, place.1, about(save, c, folder));
    let file = save.file.clone();
    let title = save.name.clone();
    let label = format!("{title}, {subtitle}, {}", said.shown());
    atlas::item(&format!("saves-item-{at}"), label, selected)
        .role("option")
        .h(ROW)
        .gap(12.0)
        .child(picture(s, save, k))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(title)
                                .font(k.ty.ui_medium)
                                .color(t.ink)
                                .shrink()
                                .min_w(0.0)
                                .truncate(),
                        )
                        .child(el().grow(1.0))
                        .children((save.bytes > 0).then(|| {
                            text(megabytes(save.bytes))
                                .font(k.ty.text_xsmall)
                                .color(t.faint)
                        })),
                )
                .child(text(subtitle).font(k.ty.small).color(t.sub).truncate())
                .child(badges),
        )
        .on_press(move |s: &mut App| act(s, Action::SavesSelect { name: file.clone() }))
}

/// A save's own picture, or RimHub's landscape for it.
fn picture(s: &App, save: &Save, k: &Kit) -> El {
    let _ = k;
    let frame = el()
        .w(PICTURE.0)
        .h(PICTURE.1)
        .radius(4.0)
        .clip_rounded(4.0)
        .fill(atlas::t().well);
    let pixels = save
        .preview
        .as_ref()
        .and_then(|p| s.images.get(p, crate::images::THUMB));
    match pixels {
        Some(px) => frame.pixels_fit(&px, rune::SurfaceFit::Fill),
        None => frame.child(
            atlas::landscape(&format!("saves-art-{}", save.file), seed(&save.file), false)
                .w_full()
                .h_full(),
        ),
    }
}

/// A row in a list of what's missing or added: a glyph, the name, and why.
fn mod_line(
    glyph: &'static rune::Icon,
    name: &str,
    why: Option<&str>,
    tone: rune::Color,
    k: &Kit,
) -> El {
    row()
        .w_full()
        .h(24.0)
        .gap(8.0)
        .center_y()
        .child(icon(glyph, 14.0).color(tone))
        .child(
            text(name.to_owned())
                .font(k.ty.small)
                .color(atlas::t().ink)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .child(el().grow(1.0))
        .children(why.map(|w| {
            text(w.to_owned())
                .font(k.ty.text_xsmall)
                .color(atlas::t().faint)
        }))
}

fn more_button(hidden: usize, open: bool, k: &Kit) -> El {
    let (label, on) = match open {
        true => (tr!("Show the first {}", LISTED), false),
        false => (tr!("{} more", hidden), true),
    };
    row().child(
        Button::new(label)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| act(s, Action::SavesShowAll { on }))
            .build(k)
            .key(if on {
                "saves-show-all"
            } else {
                "saves-show-fewer"
            }),
    )
}

/// A recording's button in the gallery.
fn recording_button(
    label: String,
    key: &str,
    id: Option<String>,
    frame: Option<usize>,
    k: &Kit,
) -> El {
    Button::new(label)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .on_press(move |s: &mut App| {
            act(
                s,
                Action::SavesGallery {
                    open: true,
                    colony: id.clone(),
                    frame,
                },
            )
        })
        .build(k)
        .key(key.to_owned())
}

/// The inline gallery: the recordings of this save's world, and one picture at a time.
fn recording_gallery(s: &App, save: &Save, k: &Kit) -> Option<El> {
    let gallery = s.saves.gallery.as_ref()?;
    let quiet = |label: String| text(label).font(k.ty.small).color(atlas::t().sub).wrap();
    let controls = row()
        .w_full()
        .center_y()
        .flex_wrap()
        .gap(6.)
        .children(gallery.colony.as_ref().map(|_| {
            recording_button(
                tr("All recordings").into(),
                "saves-recordings",
                None,
                None,
                k,
            )
        }))
        .child(
            Button::new(if s.timelapse.editor.is_some() {
                tr("Return to editor")
            } else {
                tr("Capture settings")
            })
            .control_size(ControlSize::Large)
            .variant(ButtonVariant::Neutral)
            .on_press(|s: &mut App| {
                act(
                    s,
                    Action::Screen {
                        screen: crate::layout::Screen::Timelapse,
                    },
                )
            })
            .build(k)
            .key("saves-capture-settings"),
        );
    let mut pane = col()
        .key("saves-gallery")
        .role("region")
        .label(tr("Timelapse"))
        .w_full()
        .gap(8.)
        .child(atlas::label(tr("Recordings")))
        .child(controls);
    if s.timelapse.is_scanning() {
        return Some(pane.child(quiet(tr("Looking for recordings…").into())));
    }
    let Some(found) = &s.timelapse.found else {
        return Some(pane.child(quiet(tr("No recording folders available").into())));
    };
    if !found.missing.is_empty() {
        pane = pane.child(quiet(tr_n!(
            found.missing.len(),
            "{} recording folder unavailable",
            "{} recording folders unavailable"
        )));
    }
    let keep = s.timelapse.keep_reloaded;
    let Some(id) = &gallery.colony else {
        let mut maps = crate::saves::recordings(s, save).peekable();
        if maps.peek().is_none() {
            return Some(pane.child(quiet(tr("No matching recordings").into())));
        }
        pane = pane.child(quiet(
            if save.seed().is_some() {
                tr("Same world seed. Choose a map.")
            } else {
                tr("World seed unknown. Showing all recordings.")
            }
            .into(),
        ));
        for c in maps {
            let map = if let Some(name) = &c.name {
                format!("{} · {}", name, c.map)
            } else {
                c.map.clone()
            };
            let mut parts = vec![c.seed.clone(), map];
            if let Some(tile) = &c.tile {
                parts.push(tr!("tile {}", tile));
            }
            let count = c.shown(keep).count();
            parts.push(tr_n!(count, "{} frame", "{} frames"));
            if let (Some(first), Some(last)) = (c.first(keep), c.last(keep)) {
                parts.push(format!("{} – {}", first.said(), last.said()));
            }
            pane = pane.child(
                row()
                    .w_full()
                    .gap(8.)
                    .center_y()
                    .child(quiet(parts.join(" · ")).grow(1.).min_w(0.))
                    .children((count > 0).then(|| {
                        recording_button(
                            tr("Preview").into(),
                            &format!("saves-map-{}", c.id),
                            Some(c.id.clone()),
                            None,
                            k,
                        )
                    })),
            );
        }
        return Some(pane);
    };
    let Some(c) = crate::saves::recordings(s, save).find(|c| &c.id == id) else {
        return Some(pane.child(quiet(tr("Recording unavailable").into())));
    };
    let count = c.shown(keep).count();
    let at = gallery.frame;
    let Some(frame) = c.shown(keep).nth(at) else {
        return Some(pane.child(quiet(tr("Frame unavailable").into())));
    };
    let image = el()
        .key("saves-recording-preview")
        .w_full()
        .h(190.)
        .center()
        .radius(6.)
        .fill(atlas::t().well);
    let image = match s
        .images
        .get(&c.folder.join(&frame.file), crate::images::HERO)
    {
        Some(px) => image.pixels_fit(&px, rune::SurfaceFit::Fit),
        None => image.child(quiet(tr("Frame unavailable").into())),
    };
    let mut caption = vec![c.title(), tr!("Frame {} of {}", at + 1, count)];
    if let Some(date) = frame.date {
        caption.push(date.said());
    }
    let mut strip = row().w_full().center_y().flex_wrap().gap(6.);
    // One hero and at most three thumbnails regardless of recording length.
    let mut previous = None;
    for index in [0, (count - 1) / 2, count - 1] {
        if previous == Some(index) {
            continue;
        }
        previous = Some(index);
        let Some(sample) = c.shown(keep).nth(index) else {
            continue;
        };
        let id = id.clone();
        let label = tr!("Frame {} of {}", index + 1, count);
        let tile = el()
            .role("button")
            .focusable(true)
            .label(label.clone())
            .help(label)
            .key(format!("saves-frame-{index}"))
            .size(66., 42.)
            .center()
            .radius(4.)
            .border(
                if index == at { 2. } else { 1. },
                if index == at {
                    atlas::t().focus
                } else {
                    atlas::t().line
                },
            )
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::SavesGallery {
                        open: true,
                        colony: Some(id.clone()),
                        frame: Some(index),
                    },
                )
            });
        strip = strip.child(
            match s
                .images
                .get(&c.folder.join(&sample.file), crate::images::THUMB)
            {
                Some(px) => tile.child(el().size(62., 38.).pixels_fit(&px, rune::SurfaceFit::Fill)),
                None => tile.child(quiet((index + 1).to_string())),
            },
        );
    }
    let nav = row()
        .w_full()
        .center_y()
        .gap(6.)
        .flex_wrap()
        .children(at.checked_sub(1).map(|i| {
            recording_button(
                tr("Previous").into(),
                "saves-frame-prev",
                Some(id.clone()),
                Some(i),
                k,
            )
        }))
        .children((at + 1 < count).then(|| {
            recording_button(
                tr("Next").into(),
                "saves-frame-next",
                Some(id.clone()),
                Some(at + 1),
                k,
            )
        }));
    Some(
        pane.child(quiet(caption.join(" · ")))
            .child(image)
            .child(strip)
            .child(nav),
    )
}

/// The selected save against the load order: its verdict, what using it changes, the
/// differences, its colony facts, and the gallery.
fn compared(s: &App, k: &Kit) -> El {
    let t = atlas::t();
    let side = col()
        .key("saves-compare")
        .role("region")
        .label(tr("The selected save against the load order"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0);
    let Some(at) = s.saves.selected.filter(|at| s.saves.shown.contains(at)) else {
        return side.child(atlas::empty(
            "saves-none-selected",
            &lucide::SAVE,
            tr("Pick a save"),
            tr("Compare its mods with the current load order."),
            None,
        ));
    };
    let Some(save) = s.saves.get(at) else {
        return side;
    };
    let all = crate::saves::compared(s);
    let c = all.get(at).and_then(Option::as_ref);
    let said = Said::of(c);
    let mut info = vec![when(save.modified)];
    if let Some((pos, of)) = place(s, at).filter(|(_, of)| *of > 1) {
        info.push(tr!("Save {} of {}", pos, of));
    }
    if let Some(name) = save.colony_name().filter(|name| *name != save.name) {
        info.push(name.into());
    }
    if save.bytes > 0 {
        info.push(megabytes(save.bytes));
    }
    if s.saves.read.as_ref().is_some_and(|r| r.rimsaves) {
        info.push(tr!("in {}", save.folder));
    }

    // The verdict: an icon and words in the colour of what it means.
    let tone = match said.verdict {
        Some(Verdict::Same) => Tone::Ready,
        Some(Verdict::Differs) => Tone::Neutral,
        Some(Verdict::Unreadable) | None => Tone::Error,
        Some(Verdict::Breaks) if said.not_installed > 0 => Tone::Error,
        _ => Tone::Warning,
    };
    let shown = match &save.header {
        Err(why) => tr!("Can't be read: {}", why),
        Ok(_) => said.shown(),
    };
    let verdict = row()
        .key("saves-verdict")
        .role("status")
        .label(shown.clone())
        .w_full()
        .gap(8.0)
        .child(icon(tone_glyph(tone), k.text_size(16.0)).color(tone.color()))
        .child(
            text(shown)
                .font(k.ty.small_medium)
                .color(tone.color())
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        );

    // What each action changes, said beside it.
    let file = save.file.clone();
    let use_list = atlas::when(
        atlas::button(
            "saves-use-list",
            tr("Use this save's mod list"),
            Kind::Primary,
            Some(&lucide::LIST),
        ),
        said.usable(),
        move |s: &mut App| {
            act(
                s,
                Action::SavesUseList {
                    name: Some(file.clone()),
                },
            )
        },
    )
    .help(tr(
        "Make the load order this save's mods, in its order (undo takes it back; Save writes it)",
    ));
    let file = save.file.clone();
    let resume = crate::play::has_resume(s).then(|| {
        atlas::button("saves-resume", tr("Resume"), Kind::Secondary, None)
            .on_press(move |s: &mut App| act(s, Action::ResumeSave { file: file.clone() }))
            .help(tr(
                "Start RimWorld with this save after checking its mod order",
            ))
    });
    let gallery = atlas::button(
        "saves-timelapse",
        if s.saves.gallery.is_some() {
            tr("Hide recordings")
        } else {
            tr("Timelapse")
        },
        Kind::Secondary,
        None,
    )
    .on_press(|s: &mut App| {
        act(
            s,
            Action::SavesGallery {
                open: s.saves.gallery.is_none(),
                colony: None,
                frame: None,
            },
        )
    })
    .help(tr("Browse recordings and capture settings"));
    let map = crate::saves::map_picture(s, save).map(|_| {
        let file = save.file.clone();
        atlas::button("saves-full-map", tr("Open full map"), Kind::Secondary, None)
            .on_press(move |s: &mut App| act(s, Action::SavesOpenMap { name: file.clone() }))
            .help(tr("The newest recorded picture of the whole map"))
    });
    let actions = row()
        .key("saves-compare-actions")
        .w_full()
        .gap(8.0)
        .flex_wrap()
        .center_y()
        .child(use_list)
        .children(resume)
        .child(gallery)
        .children(map);
    let mut consequences = col().w_full().gap(4.0).child(atlas::meta(tr(
        "Use this list changes only the load order. Save writes it to the game. Undo restores the previous order.",
    )));
    if crate::play::has_resume(s) {
        consequences = consequences.child(atlas::meta(tr(
            "Resume starts RimWorld on this save. The newest save is backed up first.",
        )));
    }

    let picture = save
        .preview
        .as_deref()
        .and_then(|p| s.images.get(p, crate::images::HERO))
        .map(|pixels| {
            el().key("saves-preview")
                .w_full()
                .h(360.0)
                .radius(8.0)
                .clip_rounded(8.0)
                .fill(t.well)
                .pixels_fit(&pixels, rune::SurfaceFit::Fit)
        });
    // A readable column: on a wide window, "not installed" stays near the name it's about.
    let mut content = col()
        .w_full()
        .max_w(720.0)
        .gap(12.0)
        .padding(20.0)
        .children(picture)
        .child(atlas::heading("saves-name", save.name.clone()))
        .child(atlas::meta(info.join(" · ")).key("saves-info"))
        .child(verdict)
        .child(actions)
        .child(consequences);

    if let Some(c) = c {
        content = content
            .child(atlas::divider())
            .child(differences(s, c, &said, k));
    }
    if !save.facts.is_empty() {
        content = content
            .child(atlas::divider())
            .child(atlas::label(tr("Colony")))
            .child(save.facts.iter().fold(
                col().key("saves-facts").w_full().gap(2.0),
                |col, (name, value)| {
                    col.child(
                        row()
                            .w_full()
                            .gap(12.0)
                            .center_y()
                            .child(
                                text(name.to_string())
                                    .font(k.ty.small)
                                    .color(t.sub)
                                    .w(110.0),
                            )
                            .child(
                                text(value.clone())
                                    .font(k.ty.small)
                                    .color(t.ink)
                                    .shrink()
                                    .min_w(0.0)
                                    .truncate(),
                            ),
                    )
                },
            ));
    }
    if let Some(backups) = &save.backups {
        content = content
            .child(atlas::divider())
            .child(earlier_versions(s, save, backups, k));
    }
    if c.is_some() {
        content = content
            .child(atlas::divider())
            .child(keep_as_list(s, save, k));
    }
    if let Some(gallery) = recording_gallery(s, save, k) {
        content = content.child(atlas::divider()).child(gallery);
    }
    side.child(
        col()
            .key("saves-compare-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(content)
            .scroll_bar(k),
    )
}

/// The versions UI Rethemed - Saves kept when this save was saved over, newest first.
fn earlier_versions(
    s: &App,
    save: &Save,
    backups: &rimstack_core::rimworld::savemods::Backups,
    k: &Kit,
) -> El {
    let t = atlas::t();
    let file = save.file.clone();
    let made_up = s.saves.read.as_ref().is_some_and(|r| r.dir.is_none());
    let open = Button::new(tr("Open folder"))
        .icon(&lucide::FOLDER)
        .variant(ButtonVariant::Neutral)
        .disabled(made_up)
        .on_press(move |s: &mut App| act(s, Action::SavesOpenVersions { name: file.clone() }))
        .build(k)
        .key("saves-open-versions")
        .help(match made_up {
            true => tr("Made-up saves have no folder: start with --installed"),
            false => tr("Copies UI Rethemed - Saves kept each time this save was saved over"),
        });
    col()
        .key("saves-versions")
        .role("region")
        .label(tr("Earlier versions"))
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .flex_wrap()
                .gap(12.0)
                .child(atlas::label(tr("Earlier versions")))
                .child(open),
        )
        .child(
            col().key("saves-versions-list").w_full().gap(2.0).children(
                backups
                    .saved
                    .iter()
                    .map(|time| text(time.clone()).font(k.ty.small).color(t.sub)),
            ),
        )
}

/// The glyph a verdict's tone shows, so the colour is never alone.
fn tone_glyph(tone: Tone) -> &'static rune::Icon {
    match tone {
        Tone::Ready => &lucide::CHECK,
        Tone::Warning => &lucide::ALERT,
        Tone::Error => &lucide::CIRCLE_ALERT,
        Tone::Neutral | Tone::Accent => &lucide::INFO,
    }
}

/// What's missing, added and moved, each list cut at `LISTED` until asked for all.
fn differences(s: &App, c: &Compared, said: &Said, k: &Kit) -> El {
    let t = atlas::t();
    let mut out = col().key("saves-differences").w_full().gap(4.0);
    if said.other_game {
        out = out.child(atlas::label(tr("Other game version"))).child(
            text(tr!(
                "Saved with RimWorld {}, not the installed version",
                c.game_version
            ))
            .font(k.ty.small)
            .color(k.c.warning.fg)
            .wrap(),
        );
    }
    let cut = |n: usize| if s.saves.show_all { n } else { n.min(LISTED) };
    if !c.missing.is_empty() {
        out = out.child(atlas::label(tr!(
            "Missing from the load order · {}",
            c.missing.len()
        )));
        for gone in c.missing.iter().take(cut(c.missing.len())) {
            out = out.child(match gone.installed {
                true => mod_line(
                    &lucide::MINUS,
                    &gone.name,
                    Some(tr("not active")),
                    k.c.warning.fg,
                    k,
                ),
                false => mod_line(
                    &lucide::CIRCLE_ALERT,
                    &gone.name,
                    Some(tr("not installed")),
                    k.c.danger.fg,
                    k,
                ),
            });
        }
        if c.missing.len() > LISTED {
            out = out.child(more_button(c.missing.len() - LISTED, s.saves.show_all, k));
        }
    }
    if !c.added.is_empty() {
        out = out.child(atlas::label(tr!("Added since · {}", c.added.len())));
        for name in c.added.iter().take(cut(c.added.len())) {
            out = out.child(mod_line(&lucide::PLUS, name, None, t.faint, k));
        }
        if c.added.len() > LISTED {
            out = out.child(more_button(c.added.len() - LISTED, s.saves.show_all, k));
        }
    }
    if c.reordered {
        out = out.child(atlas::label(tr("Order"))).child(
            text(tr("Shared mods are in a different order now"))
                .font(k.ty.small)
                .color(t.ink)
                .wrap(),
        );
    }
    out
}

/// Keeps the save's mods as a named list, to load later from the Lists screen.
fn keep_as_list(s: &App, save: &Save, k: &Kit) -> El {
    let typed = !s.saves.list_name.text.trim().is_empty();
    let file = save.file.clone();
    let keep = move |s: &mut App| {
        let name = s.saves.list_name.text.trim().to_string();
        if !name.is_empty() {
            act(
                s,
                Action::SavesKeepList {
                    name,
                    save: Some(file.clone()),
                },
            );
        }
    };
    let input = TextInput::new(&s.saves.list_name)
        .placeholder(tr("Keep its mods as a list…"))
        .label(tr("Name for a list of this save's mods"))
        .width(None)
        .on_edit(|s: &mut App| &mut s.saves.list_name)
        .on_submit({
            let keep = keep.clone();
            move |s: &mut App, _: &mut Tx| keep(s)
        })
        .build(k)
        .key("saves-list-name")
        .grow(1.0)
        .min_w(0.0);
    col()
        .w_full()
        .gap(6.0)
        .child(atlas::label(tr("Keep as a list")))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(input)
                .child(
                    Button::new(tr("Keep"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Large)
                        .disabled(!typed)
                        .on_press(keep)
                        .build(k)
                        .key("saves-keep-list")
                        .help(tr(
                            "Keep this save's mods under the name typed, on the Lists screen",
                        )),
                ),
        )
        .child(
            text(tr(
                "Saves a list of its mods on the Lists screen. Your load order isn't changed.",
            ))
            .font(k.ty.small)
            .color(atlas::t().sub)
            .wrap(),
        )
}

/// Keys on the Saves screen: Up/Down/Home/End pick a save, Return uses its mods, Ctrl+F
/// filters. Up and Down walk the open colony's saves when it has several. Text fields keep their
/// own keys.
pub fn on_key(s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    use rune::Key;
    if ev.is_command('f') {
        tx.focus("saves-filter", true);
        return true;
    }
    if tx.text_focused() || s.saves.shown.is_empty() {
        return false;
    }
    let order = match open_colony(s) {
        Some(members) if members.len() > 1 => members,
        _ => s.saves.shown.clone(),
    };
    let last = order.len() - 1;
    let pos = s
        .saves
        .selected
        .and_then(|at| order.iter().position(|&x| x == at));
    let to = match ev.key {
        Key::Up => pos.map_or(0, |p| p.saturating_sub(1)),
        Key::Down => pos.map_or(0, |p| (p + 1).min(last)),
        Key::Home => 0,
        Key::End => last,
        Key::Enter if s.saves.gallery.is_none() => {
            act(s, Action::SavesUseList { name: None });
            return true;
        }
        _ => return false,
    };
    let at = order[to];
    if let Some(file) = s.saves.get(at).map(|save| save.file.clone()) {
        act(s, Action::SavesSelect { name: file });
        tx.scroll_center_unless_visible_in_instant("saves-list", format!("saves-item-{at}"));
    }
    true
}
