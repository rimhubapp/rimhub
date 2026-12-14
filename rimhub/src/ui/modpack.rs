//! The modpack surfaces. An export is a workspace on the Lists page (`workspace`): the mods of the
//! load order, each with its settings files beneath it, on the left; the pack's cover, title,
//! description and tags on the right, folded behind a view when the window is narrow. Save and
//! Export stay in a footer in view. A profile's settings and the import preview stay dialogs.
//! They build actions; the logic is in `crate::modpack::flow`.

use std::collections::HashMap;
use std::path::Path;

use crate::language::tr;
use crate::modpack::Source;
use crate::modpack::flow::{Draft, DraftFile, DraftMod, Missing, Preview, Status, queued_message};
use crate::{tr, tr_n};
use rune::{Cursor, El, FileDialogOptions, GrowthSpec, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Checkbox, Dialog, Kit, TextArea, TextInput};

use super::act;
use super::atlas::{self, Kind, Tone};
use super::lucide;
use crate::app::{Action, App};

/// A cover tile in the gallery: its picture's size in points.
const TILE: (f32, f32) = (132.0, 74.0);

fn size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    }
}

fn scroller(key: &str, k: &Kit) -> El {
    col()
        .key(key.to_owned())
        .w_full()
        .max_h(220.0)
        .px(10.0)
        .py(8.0)
        .gap(4.0)
        .radius(6.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak)
        .scroll(ScrollSpec::default())
}

fn line(says: String, k: &Kit) -> El {
    text(says)
        .font(k.ty.text_xsmall)
        .color(k.c.text_base)
        .wrap()
}

fn quiet(says: String, k: &Kit) -> El {
    text(says).font(k.ty.small).color(k.c.text_muted).wrap()
}

fn checkbox(check: Checkbox, label: String, k: &Kit) -> El {
    check
        .label(label.clone())
        .hide_label()
        .build(k)
        .w_full()
        .gap(0.0)
        .child(
            text(label.clone())
                .font(k.ty.text_xsmall.lh(k.text_size(24.0)))
                .color(k.c.text_base)
                .ml(12.0)
                .truncate()
                .help_when_truncated(label)
                .a11y_hidden(),
        )
}

/// A control that presses only while `enabled`: dimmed and out of the tab order otherwise.
fn gated(e: El, enabled: bool) -> El {
    match enabled {
        true => e,
        false => e.disabled(true).cursor(Cursor::Default).opacity(0.45),
    }
}

/// A dialog's footer: Cancel, and the one main action.
fn footer(cancel: (&str, Action), go: El) -> El {
    let (key, action) = cancel;
    row()
        .w_full()
        .gap(8.0)
        .px(18.0)
        .py(12.0)
        .center_y()
        .child(el().grow(1.0))
        .child(
            atlas::button(key, tr("Cancel"), Kind::Secondary, None)
                .on_press(move |s: &mut App| act(s, action.clone())),
        )
        .child(go)
}

// ---- The export workspace ----

/// The export on the Lists page: the mods of the load order with their settings files beneath
/// each one, and the pack's cover, title, description and tags. Back returns to where the export
/// was opened from.
pub fn workspace(s: &App, draft: &Draft, k: &Kit) -> El {
    let pad = atlas::gutter(s);
    let narrow = atlas::narrow(s);
    let details = narrow && s.modpack.details;
    let header = row()
        .w_full()
        .flex_wrap()
        .gap(12.0)
        .center_y()
        .px(pad)
        .pt(if narrow { 12.0 } else { 20.0 })
        .child(
            atlas::button(
                "modpack-export-cancel",
                tr("Back"),
                Kind::Secondary,
                Some(&lucide::ARROW_LEFT),
            )
            .help(tr("Close the export and go back to where it was opened"))
            .on_press(|s: &mut App| act(s, Action::ModpackExportCancel)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(220.0)
                .gap(2.0)
                .child(atlas::display("modpack-export-title", tr("Export modpack")))
                .child(atlas::meta(tr(
                    "Choose the mods and settings to include. The load order is not changed.",
                ))),
        );
    let title = row().w_full().px(pad).pt(12.0).pb(12.0).child(
        TextInput::new(&s.modpack.editor.name)
            .label(tr("Pack name"))
            .placeholder(tr("Name this modpack"))
            .width(None)
            .height(atlas::control_height())
            .on_edit(|s: &mut App| &mut s.modpack.editor.name)
            .build(k)
            .key("pack-name")
            .w_full(),
    );
    let views = narrow.then(|| {
        row().w_full().px(pad).pb(8.0).child(atlas::tabs(
            "pack-views",
            tr("Pack view"),
            vec![
                atlas::tab("pack-view-mods", tr("Mods"), !details)
                    .on_press(|s: &mut App| s.modpack.details = false),
                atlas::tab("pack-view-details", tr("Details"), details)
                    .on_press(|s: &mut App| s.modpack.details = true),
            ],
        ))
    });
    let body = match (narrow, details) {
        (true, true) => row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(pad)
            .child(details_pane(s, k).grow(1.0)),
        (true, false) => row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(pad)
            .child(mods_pane(s, draft, k).grow(1.0)),
        (false, _) => row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(pad)
            .gap(32.0)
            .child(mods_pane(s, draft, k).grow(1.0))
            .child(details_pane(s, k).w(300.0)),
    };
    atlas::page("modpack-export-dialog")
        .child(header)
        .child(title)
        .children(views)
        .child(body)
        .child(actions_bar(s, draft))
}

/// One row of the inclusion list: a mod, or one of its settings files beneath it.
#[derive(Clone, Copy)]
enum Row {
    Mod(usize),
    File(usize),
}

/// The inclusion list's rows for a search: each mod that matches (or has a file that does), then
/// its settings files while it's in the pack, so a mod left out drops its files from the list.
fn rows(draft: &Draft, query: &str) -> Vec<Row> {
    let mut files: HashMap<u32, Vec<usize>> = HashMap::new();
    for (at, f) in draft.files.iter().enumerate() {
        files.entry(f.uid).or_default().push(at);
    }
    let mut out = Vec::new();
    for (at, pick) in draft.picks.iter().enumerate() {
        let beneath: &[usize] = files.get(&pick.uid).map(|v| v.as_slice()).unwrap_or(&[]);
        let whole = pick.query.contains(query);
        let shown = |f: usize| whole || draft.files[f].query.contains(query);
        if !whole && !beneath.iter().any(|&f| shown(f)) {
            continue;
        }
        out.push(Row::Mod(at));
        if pick.on {
            out.extend(beneath.iter().copied().filter(|&f| shown(f)).map(Row::File));
        }
    }
    out
}

/// The mods of the load order, with a search over them and the settings files beneath.
fn mods_pane(s: &App, draft: &Draft, k: &Kit) -> El {
    let query = s.modpack.editor.search.text.trim().to_lowercase();
    let shown = rows(draft, &query);
    let n = shown.len();
    let mods = shown.iter().filter(|r| matches!(r, Row::Mod(_))).count();
    let kit = k.clone();
    let height = atlas::control_height();
    let list = col()
        .key("modpack-export-mod-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((s.modpack.revision, s.settings.prefs.language.as_deref()))
        .virtual_rows(
            n,
            height,
            |_: &App, i| i.to_string().into(),
            move |s: &App, i| {
                let Some(d) = s.modpack.export.as_ref() else {
                    return el().h(height);
                };
                match shown.get(i).copied() {
                    Some(Row::Mod(at)) => match d.picks.get(at) {
                        Some(m) => mod_row(m, height, &kit),
                        None => el().h(height),
                    },
                    Some(Row::File(at)) => match d.files.get(at) {
                        Some(f) => file_row(f, d.file_locked(f), height, &kit),
                        None => el().h(height),
                    },
                    None => el().h(height),
                }
            },
        );
    let small = |label: &str, key: &str, all: bool| {
        atlas::button(key, label, Kind::Quiet, None)
            .on_press(move |s: &mut App| act(s, Action::ModpackExportMods { all }))
    };
    let toolbar = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(
            atlas::meta(tr!("{} selected · {} shown", draft.mods_on(), mods))
                .key("modpack-export-mods-count"),
        )
        .child(el().grow(1.0))
        .child(small(tr("Active"), "modpack-export-mods-all", true))
        .child(small(tr("None"), "modpack-export-mods-none", false));
    let search = TextInput::new(&s.modpack.editor.search)
        .label(tr("Search pack"))
        .placeholder(tr("Search mods, package IDs or sources"))
        .width(None)
        .height(atlas::control_height())
        .on_edit(|s: &mut App| &mut s.modpack.editor.search)
        .on_change(|s: &mut App, _: &mut Tx| {
            s.modpack.revision += 1;
        })
        .build(k)
        .w_full()
        .key("pack-search");
    let waiting = draft
        .waiting
        .then(|| quiet(tr("Reading mod settings…").into(), k).key("modpack-export-waiting"));
    let empty = (n == 0).then(|| quiet(tr("No matching mods").into(), k));
    let scroll = col()
        .key("modpack-export-files")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(4.0)
        .scroll(ScrollSpec::default())
        .child(list)
        .children(empty);
    col()
        .key("modpack-export-mods")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(8.0)
        .child(atlas::label(tr("Mods")))
        .child(search)
        .child(toolbar)
        .children(waiting)
        .child(scroll)
}

fn mod_row(m: &DraftMod, height: f32, k: &Kit) -> El {
    let name = format!("#{}", m.uid);
    el().w_full().h(height).child(
        checkbox(
            Checkbox::new(m.on).on_toggle(move |s: &mut App| {
                act(s, Action::ModpackExportMod { name: name.clone() })
            }),
            format!("{}  ·  {}", m.name, m.source),
            k,
        )
        .key(format!("modpack-export-mod-{}", m.uid)),
    )
}

/// A settings file beneath its mod: indented, so it reads as the mod's config.
fn file_row(f: &DraftFile, locked: bool, height: f32, k: &Kit) -> El {
    let file = f.file.clone();
    el().w_full().h(height).pl(28.0).child(
        checkbox(
            Checkbox::new(f.on)
                .disabled(locked)
                .on_toggle(move |s: &mut App| {
                    act(s, Action::ModpackExportToggle { file: file.clone() })
                }),
            format!("{} · {}", f.file, size(f.bytes)),
            k,
        )
        .key(format!("modpack-export-file-{}", f.file)),
    )
}

/// The pack's own details: its cover gallery, description, tags, and the drafts it was kept as.
fn details_pane(s: &App, k: &Kit) -> El {
    let e = &s.modpack.editor;
    let description = TextArea::new(&e.description)
        .label(tr("Description"))
        .placeholder(tr("Describe this modpack"))
        .rows(3)
        .width(None)
        .on_edit(|s: &mut App| &mut s.modpack.editor.description)
        .build(k)
        .key("pack-description")
        .w_full();
    let tags = TextInput::new(&e.tags)
        .label(tr("Tags"))
        .placeholder(tr("Tags, separated by commas"))
        .width(None)
        .height(atlas::control_height())
        .on_edit(|s: &mut App| &mut s.modpack.editor.tags)
        .build(k)
        .key("pack-tags")
        .w_full();
    col()
        .key("pack-details-pane")
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .gap(20.0)
        .scroll(ScrollSpec::default())
        .child(gallery(s))
        .child(description)
        .child(tags)
        .child(atlas::meta(tr(
            "Descriptions, tags and image links stay in local drafts. No uploads.",
        )))
        .child(saved_drafts(s, k))
}

fn add_image(_: &mut App, tx: &mut Tx) {
    tx.open_file(
        FileDialogOptions::new().filter(tr("Images"), &["png", "jpg", "jpeg"]),
        |s: &mut App, picked, _: &mut Tx| {
            if let Ok(Some(path)) = picked {
                act(
                    s,
                    Action::ModpackDraftEdit {
                        field: "image".into(),
                        value: path.display().to_string(),
                    },
                );
            }
        },
    );
}

/// The cover gallery: up to six local images, the first of which is the cover.
fn gallery(s: &App) -> El {
    let e = &s.modpack.editor;
    let add = {
        let button = atlas::button(
            "pack-add-image",
            tr("Add image…"),
            Kind::Secondary,
            Some(&lucide::IMAGE),
        )
        .help(tr("PNG or JPEG. The first image is the cover."));
        match e.images.len() < 6 {
            true => button.on_press_tx(|s: &mut App, tx: &mut Tx| add_image(s, tx)),
            false => gated(button, false),
        }
    };
    let pictures = match e.images.is_empty() {
        true => col()
            .w_full()
            .gap(12.0)
            .child(
                atlas::landscape("pack-cover-empty", 0, false)
                    .size(TILE.0, TILE.1)
                    .radius(8.0)
                    .clip_rounded(8.0),
            )
            .child(atlas::meta(tr(
                "No cover yet. Add up to six images; the first one is the cover.",
            ))),
        false => e
            .images
            .iter()
            .enumerate()
            .fold(row().w_full().gap(12.0).flex_wrap(), |r, (i, path)| {
                r.child(tile(s, i, path))
            }),
    };
    col()
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(atlas::label(tr("Cover")))
                .child(el().grow(1.0))
                .child(atlas::meta(tr!("{} of 6 images", e.images.len()))),
        )
        .child(pictures)
        .child(add)
}

/// One image of the gallery: its picture, whether it is the cover, and what to do with it.
fn tile(s: &App, i: usize, path: &str) -> El {
    let t = atlas::t();
    let file = Path::new(path)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let frame = el()
        .size(TILE.0, TILE.1)
        .radius(8.0)
        .clip_rounded(8.0)
        .fill(t.well)
        .border(1.0, t.line);
    let frame = match s
        .images
        .get(Path::new(path), crate::images::Want::Fill(264, 148))
    {
        Some(pixels) => frame.pixels_fit(&pixels, rune::SurfaceFit::Fill),
        None => frame
            .center()
            .child(icon(&lucide::IMAGE, 20.0).color(t.faint)),
    };
    let cover = (i == 0).then(|| atlas::pill("pack-cover-mark", Tone::Accent, tr("Cover")));
    let make_cover = (i > 0).then(|| {
        let value = path.to_string();
        atlas::button(
            &format!("pack-cover-{i}"),
            tr("Make cover"),
            Kind::Quiet,
            None,
        )
        .on_press(move |s: &mut App| {
            act(
                s,
                Action::ModpackDraftEdit {
                    field: "cover".into(),
                    value: value.clone(),
                },
            )
        })
    });
    let value = path.to_string();
    let remove = atlas::button(
        &format!("pack-remove-image-{i}"),
        tr("Remove"),
        Kind::Quiet,
        None,
    )
    .on_press(move |s: &mut App| {
        act(
            s,
            Action::ModpackDraftEdit {
                field: "remove_image".into(),
                value: value.clone(),
            },
        )
    });
    col()
        .w(TILE.0)
        .min_w(0.0)
        .gap(6.0)
        .child(frame)
        .child(atlas::meta(file).truncate())
        .child(
            row()
                .w_full()
                .gap(4.0)
                .center_y()
                .flex_wrap()
                .children(cover)
                .children(make_cover)
                .child(remove),
        )
}

/// The draft library: reopen a saved draft in place of the current edits, or save a new one.
fn saved_drafts(s: &App, k: &Kit) -> El {
    let e = &s.modpack.editor;
    let waiting = s.modpack.export.as_ref().is_some_and(|d| d.waiting);
    let open = e.ready() && !waiting;
    let refresh = atlas::when(
        atlas::button(
            "pack-refresh",
            tr("Refresh"),
            Kind::Quiet,
            Some(&lucide::REFRESH),
        ),
        !(e.busy() || s.lists.own.is_none()),
        |s: &mut App| act(s, Action::ModpackDraftRefresh),
    );
    let mut list = col().key("pack-drafts").w_full().gap(8.0);
    if e.saved.is_empty() {
        list = list.child(quiet(tr("Save a draft to reopen it here.").into(), k));
    }
    for (i, item) in e.saved.iter().enumerate() {
        let name = item.name.clone();
        let entry = atlas::item(&format!("pack-open-{i}"), item.name.clone(), false)
            .help(tr("Replace current edits with this saved draft"))
            .child(atlas::item_text(item.name.clone(), item.summary()));
        list = list.child(atlas::when(entry, open, move |s: &mut App| {
            act(s, Action::ModpackDraftOpen { name: name.clone() })
        }));
    }
    col()
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(atlas::label(tr("Saved drafts")))
                .child(el().grow(1.0))
                .child(refresh),
        )
        .child(list)
}

/// The file name a pack is saved under: its name, with characters a file name can't hold cut.
fn export_file_name(name: &str) -> String {
    let safe: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .take(120)
        .collect();
    format!("{}.{}", safe, crate::modpack::EXTENSION)
}

/// The workspace's footer: what is missing or ready, then Save draft and Export. It stays in
/// view whatever the lists above it hold.
fn actions_bar(s: &App, draft: &Draft) -> El {
    let e = &s.modpack.editor;
    let pad = atlas::gutter(s);
    let named = !e.name.text.trim().is_empty();
    let mods = draft.mods_on();
    let save_on = !draft.waiting && e.ready() && named;
    let export_on = !draft.waiting && !e.busy() && !s.modpack.busy() && named && mods > 0;
    let (tone, said) = if !named {
        (
            Some(Tone::Warning),
            tr("Enter a pack name to save or export.").to_string(),
        )
    } else if mods == 0 {
        (
            Some(Tone::Warning),
            tr("Select at least one mod to export.").to_string(),
        )
    } else if draft.waiting {
        (None, tr("Reading mod settings…").to_string())
    } else if e.busy() {
        (None, tr("Working on drafts…").to_string())
    } else if !e.status.is_empty() {
        (None, e.status.clone())
    } else {
        (None, tr("Ready to export one file.").to_string())
    };
    let message = match tone {
        Some(tone) => atlas::status("pack-validation", tone, said),
        None => atlas::meta(said).key("pack-validation"),
    };
    let save = atlas::when(
        atlas::button("pack-save", tr("Save draft"), Kind::Secondary, None)
            .help(tr("Keep this draft in the library to reopen later")),
        save_on,
        |s: &mut App| act(s, Action::ModpackDraftSave),
    );
    let file = export_file_name(&e.name.text);
    let go = atlas::button("modpack-export-go", tr("Export…"), Kind::Primary, None)
        .help(tr("Choose where to save the modpack file"));
    let go = match export_on {
        true => go.on_press_tx(move |_: &mut App, tx: &mut Tx| {
            let options = FileDialogOptions {
                title: tr("Export modpack").into(),
                file_name: Some(file.clone()),
                ..FileDialogOptions::new()
            }
            .filter(tr("RimHub modpack"), &[crate::modpack::EXTENSION]);
            tx.save_file(options, |s: &mut App, picked, _: &mut Tx| {
                if let Ok(Some(path)) = picked {
                    act(
                        s,
                        Action::ModpackExportTo {
                            path: path.display().to_string(),
                        },
                    );
                }
            });
        }),
        false => gated(go, false),
    };
    col().w_full().min_w(0.0).child(atlas::divider()).child(
        col()
            .w_full()
            .px(pad)
            .py(12.0)
            .gap(8.0)
            .child(message)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(el().grow(1.0))
                    .child(save)
                    .child(go),
            ),
    )
}

// ---- Dialogs ----

/// A profile's settings: which of the files the list's order names are kept with it.
fn profile_dialog(s: &App, draft: &Draft, k: &Kit, layer: &mut Vec<El>) {
    let mut body = col().grow(1.0).min_w(0.0).gap(7.0).child(line(
        tr!(
            "{} · Select files to replace the local settings snapshot for this order.",
            draft.name
        ),
        k,
    ));
    if draft.waiting {
        body =
            body.child(quiet(tr("Reading mod settings…").into(), k).key("modpack-export-waiting"));
    } else if draft.files.is_empty() {
        body = body.child(
            quiet(
                tr("No installed mod has saved settings to put in.").into(),
                k,
            )
            .key("modpack-export-none"),
        );
    } else {
        body = body.child(line(
            tr!(
                "Settings files · {} selected",
                draft.files.iter().filter(|f| f.on).count()
            ),
            k,
        ));
        let kit = k.clone();
        let height = k.text_size(28.0);
        let files = col()
            .key("pack-file-rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows_version((s.modpack.revision, s.settings.prefs.language.as_deref()))
            .virtual_rows(
                draft.files.len(),
                height,
                |_: &App, i| i.to_string().into(),
                move |s: &App, i| {
                    let Some(d) = s.modpack.export.as_ref() else {
                        return el().h(height);
                    };
                    let Some(f) = d.files.get(i) else {
                        return el().h(height);
                    };
                    let file = f.file.clone();
                    el().h(height).w_full().child(
                        checkbox(
                            Checkbox::new(f.on).disabled(d.file_locked(f)).on_toggle(
                                move |s: &mut App| {
                                    act(s, Action::ModpackExportToggle { file: file.clone() })
                                },
                            ),
                            format!("{} · {} · {}", f.mod_name, f.file, size(f.bytes)),
                            &kit,
                        )
                        .key(format!("modpack-export-file-{}", f.file)),
                    )
                },
            );
        body = body.child(scroller("modpack-export-files", k).h(220.0).child(files));
    }
    let content = row()
        .key("modpack-export-body")
        .w_full()
        .gap(20.0)
        .px(18.0)
        .pt(14.0)
        .pb(6.0)
        .child(body)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec::default());
    let ready = !draft.waiting && !s.modpack.busy() && draft.files.iter().any(|f| f.on);
    let go = atlas::when(
        atlas::button("profile-store", tr("Save settings"), Kind::Primary, None),
        ready,
        |s: &mut App| act(s, Action::ProfileStore),
    );
    Dialog::new("modpack-export", tr("Capture profile settings"))
        .width(480.0)
        .click_outside(true)
        .fit()
        .open(true)
        .on_close(|s: &mut App| act(s, Action::ModpackExportCancel))
        .child(content)
        .footer(footer(
            ("modpack-export-cancel", Action::ModpackExportCancel),
            go,
        ))
        .build(k, layer);
}

fn missing_row(m: &Missing, index: usize, height: f32, k: &Kit) -> El {
    let source = match &m.source {
        Source::Local => tr("Get it yourself").into(),
        _ if !m.usable() => tr("This link can't be used").into(),
        Source::Workshop { id } => tr!("Steam Workshop, item {}", id),
        Source::Git { url } => tr!("Git: {}", url),
    };
    col()
        .w_full()
        .h(height)
        .child(
            checkbox(
                Checkbox::new(m.on)
                    .disabled(!m.usable())
                    .on_toggle(move |s: &mut App| act(s, Action::ModpackMissingToggle { index })),
                m.name.clone(),
                k,
            )
            .key(format!("modpack-import-missing-{}", m.package_id)),
        )
        .child(
            text(source)
                .ml(28.0)
                .font(k.ty.small)
                .color(k.c.text_muted)
                .truncate(),
        )
}

fn missing_controls(s: &App, shown: &Preview, k: &Kit) -> El {
    let height = k.text_size(42.0);
    let n = shown.missing.len();
    let kit = k.clone();
    let list = col()
        .key("modpack-import-missing-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((s.modpack.revision, s.settings.prefs.language.as_deref()))
        .virtual_rows(
            n,
            height,
            |_: &App, i| i.to_string().into(),
            move |s: &App, i| match s.modpack.import.as_ref().and_then(|p| p.missing.get(i)) {
                Some(m) => missing_row(m, i, height, &kit),
                None => el().h(height),
            },
        );
    let checked = shown.missing.iter().filter(|m| m.on).count();
    col()
        .w_full()
        .gap(8.0)
        .child(
            text(tr_n!(
                n,
                "{} mod isn't installed: get it before using the list",
                "{} mods aren't installed: get them before using the list"
            ))
            .font(k.ty.small_medium)
            .color(k.c.warning.fg)
            .wrap()
            .key("modpack-import-missing"),
        )
        .child(
            scroller("modpack-import-missing-list", k)
                .h((height * n as f32 + 18.0).min(220.0))
                .child(list),
        )
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(atlas::when(
                    atlas::button(
                        "modpack-import-get-missing",
                        tr_n!(checked, "Get {} mod", "Get {} mods"),
                        Kind::Secondary,
                        None,
                    ),
                    checked > 0,
                    |s: &mut App| act(s, Action::ModpackGetMissing),
                ))
                .child(atlas::when(
                    atlas::button(
                        "modpack-import-copy-links",
                        tr("Copy links"),
                        Kind::Secondary,
                        None,
                    ),
                    shown.missing.iter().any(Missing::usable),
                    |s: &mut App| act(s, Action::ModpackCopyLinks),
                )),
        )
        .children(
            shown
                .queued
                .map(|n| quiet(queued_message(n), k).key("modpack-import-queued")),
        )
}

fn import_dialog(s: &App, shown: &Preview, k: &Kit, layer: &mut Vec<El>) {
    let mut body = col()
        .key("modpack-import-body")
        .w_full()
        .gap(10.0)
        .px(18.0)
        .pt(14.0)
        .pb(6.0)
        .child(
            line(
                if shown.profile.is_some() {
                    tr!(
                        "{} · Apply only the selected files. Undo in History.",
                        shown.name
                    )
                } else {
                    crate::tr_count!(
                        shown.ids.len(),
                        "{}: {} mod, made with {}",
                        "{}: {} mods, made with {}",
                        shown.name,
                        shown.ids.len(),
                        shown.made_with
                    )
                },
                k,
            )
            .key("modpack-import-summary"),
        );
    if let Some(warning) = &shown.warning {
        body = body.child(
            text(warning.clone())
                .key("modpack-import-warning")
                .font(k.ty.small)
                .color(k.c.warning.fg)
                .wrap(),
        );
    }
    if !shown.missing.is_empty() {
        body = body.child(missing_controls(s, shown, k));
    }
    let running = s.live.running;
    if shown.files.is_empty() {
        body = body.child(
            quiet(tr("This modpack has no settings files.").into(), k)
                .key("modpack-import-no-files"),
        );
    } else {
        body = body.child(line(tr("Settings files").into(), k));
        let mut files = scroller("modpack-import-files", k);
        for f in &shown.files {
            let file = f.file.clone();
            let status = match f.status {
                Status::New => tr("new"),
                Status::Changed => tr("changes yours"),
                Status::Same => tr("same as yours"),
            };
            files = files.child(
                checkbox(
                    Checkbox::new(f.on).on_toggle(move |s: &mut App| {
                        act(s, Action::ModpackImportToggle { file: file.clone() })
                    }),
                    if shown.profile.is_some() {
                        format!("{} · {} · {}", f.mod_name, f.file, status)
                    } else {
                        format!("{} · {}", f.mod_name, status)
                    },
                    k,
                )
                .key(format!("modpack-import-file-{}", f.file)),
            );
        }
        body = body.child(files);
    }
    let writing = shown.files.iter().any(|f| f.on);
    if running && writing {
        body = body.child(
            text(tr(
                "RimWorld is running: settings can't be written until it closes",
            ))
            .key("modpack-import-running")
            .font(k.ty.small)
            .color(k.c.warning.fg)
            .wrap(),
        );
    }
    let go = atlas::when(
        atlas::button(
            "modpack-import-go",
            if shown.profile.is_some() {
                tr("Apply settings")
            } else {
                tr("Import")
            },
            Kind::Primary,
            None,
        ),
        !((running && writing) || (shown.profile.is_some() && !writing)),
        |s: &mut App| act(s, Action::ModpackImportConfirm),
    );
    Dialog::new(
        "modpack-import",
        if shown.profile.is_some() {
            tr("Review profile settings")
        } else {
            tr("Import modpack")
        },
    )
    .width(500.0)
    .fit()
    .open(true)
    .on_close(|s: &mut App| act(s, Action::ModpackImportCancel))
    .child(body)
    .footer(footer(
        ("modpack-import-cancel", Action::ModpackImportCancel),
        go,
    ))
    .build(k, layer);
}

/// The dialogs the modpack needs over any screen: a profile's settings and an import's preview.
/// The export of a pack is the workspace on the Lists page, not a dialog.
pub fn overlay(s: &App, k: &Kit, layer: &mut Vec<El>) {
    if let Some(draft) = s.modpack.export.as_ref().filter(|d| d.profile.is_some()) {
        profile_dialog(s, draft, k, layer);
    }
    if let Some(shown) = &s.modpack.import {
        import_dialog(s, shown, k, layer);
    }
}

/// Asks for a pack to import, then reads it.
pub fn pick(_: &mut App, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: tr("Import modpack").into(),
        ..FileDialogOptions::new()
    }
    .filter(tr("RimHub modpack"), &[crate::modpack::EXTENSION]);
    tx.open_file(options, |s: &mut App, picked, _: &mut Tx| {
        if let Ok(Some(path)) = picked {
            act(
                s,
                Action::ModpackImportFrom {
                    path: path.display().to_string(),
                },
            );
        }
    });
}
