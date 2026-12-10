//! The modpack dialogs: what goes into an export (its settings files, ticked), and the preview
//! of an import (the list, the mods that aren't installed, the settings files that would
//! change). They build actions; the logic is in `crate::modpack::flow`.

use crate::language::tr;
use crate::modpack::Source;
use crate::modpack::flow::{Draft, Preview, Status};
use crate::{tr, tr_n};
use rune::{El, FileDialogOptions, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Checkbox, ControlSize, Dialog, Kit};

use super::act;
use crate::app::{Action, App};

/// The most mods listed by name; the rest are counted.
const LISTED: usize = 8;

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
    text(says).font(k.ty.ui).color(k.c.text_base).wrap()
}

fn quiet(says: String, k: &Kit) -> El {
    text(says).font(k.ty.small).color(k.c.text_muted).wrap()
}

fn footer(cancel: (&str, Action), go: El, k: &Kit) -> El {
    let (key, action) = cancel;
    row()
        .w_full()
        .gap(8.0)
        .px(18.0)
        .py(12.0)
        .center_y()
        .child(el().grow(1.0))
        .child(
            Button::new(tr("Cancel"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| act(s, action.clone()))
                .build(k)
                .key(key.to_owned()),
        )
        .child(go)
}

fn export_dialog(draft: &Draft, k: &Kit, layer: &mut Vec<El>) {
    let mut body = col()
        .key("modpack-export-body")
        .w_full()
        .gap(10.0)
        .px(18.0)
        .pt(14.0)
        .pb(6.0)
        .child(line(
            crate::tr_count!(
                draft.mods,
                "{}: {} mod in the load order. The pack lists it and where to get it; the mod itself isn't in it.",
                "{}: {} mods in the load order. The pack lists them and where to get them; the mods themselves aren't in it.",
                draft.name,
                draft.mods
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
        body = body.child(line(tr("Settings files to include").into(), k));
        let mut files = scroller("modpack-export-files", k);
        for f in &draft.files {
            let file = f.file.clone();
            let off = if f.active { "" } else { " · off" };
            files = files.child(
                Checkbox::new(f.on)
                    .label(format!(
                        "{} · {} · {}{}",
                        f.mod_name,
                        f.file,
                        size(f.bytes),
                        off
                    ))
                    .on_toggle(move |s: &mut App| {
                        act(s, Action::ModpackExportToggle { file: file.clone() })
                    })
                    .build(k)
                    .key(format!("modpack-export-file-{}", f.file)),
            );
        }
        body = body.child(files);
    }
    let name = format!("{}.{}", draft.name, crate::modpack::EXTENSION);
    let ready = !draft.waiting;
    let go = Button::new(tr("Export…"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .disabled(!ready)
        .on_press_tx(move |_: &mut App, tx: &mut Tx| {
            let options = FileDialogOptions {
                title: tr("Export modpack").into(),
                file_name: Some(name.clone()),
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
        })
        .build(k)
        .key("modpack-export-go");
    Dialog::new("modpack-export", tr("Export modpack"))
        .width(480.0)
        .fit()
        .open(true)
        .on_close(|s: &mut App| act(s, Action::ModpackExportCancel))
        .child(body)
        .footer(footer(
            ("modpack-export-cancel", Action::ModpackExportCancel),
            go,
            k,
        ))
        .build(k, layer);
}

fn where_from(source: &Source) -> String {
    match source {
        Source::Workshop { id } => tr!("Steam Workshop, item {}", id),
        Source::Git { url } => tr!("Git: {}", url),
        Source::Local => tr("Local: get it yourself").into(),
    }
}

fn import_dialog(shown: &Preview, running: bool, k: &Kit, layer: &mut Vec<El>) {
    let mut body = col()
        .key("modpack-import-body")
        .w_full()
        .gap(10.0)
        .px(18.0)
        .pt(14.0)
        .pb(6.0)
        .child(
            line(
                crate::tr_count!(
                    shown.ids.len(),
                    "{}: {} mod, made with {}",
                    "{}: {} mods, made with {}",
                    shown.name,
                    shown.ids.len(),
                    shown.made_with
                ),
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
        body = body.child(
            line(
                tr_n!(
                    shown.missing.len(),
                    "{} mod isn't installed: get it before using the list",
                    "{} mods aren't installed: get them before using the list"
                ),
                k,
            )
            .key("modpack-import-missing"),
        );
        let mut missing = scroller("modpack-import-missing-list", k);
        for m in shown.missing.iter().take(LISTED) {
            missing = missing.child(
                col()
                    .key(format!("modpack-import-missing-{}", m.package_id))
                    .w_full()
                    .child(
                        text(m.name.clone())
                            .font(k.ty.ui)
                            .color(k.c.text_strong)
                            .truncate(),
                    )
                    .child(quiet(where_from(&m.source), k)),
            );
        }
        if shown.missing.len() > LISTED {
            missing = missing.child(quiet(tr!("…and {} more", shown.missing.len() - LISTED), k));
        }
        body = body.child(missing);
    }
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
                Checkbox::new(f.on)
                    .label(format!("{} · {}", f.mod_name, status))
                    .on_toggle(move |s: &mut App| {
                        act(s, Action::ModpackImportToggle { file: file.clone() })
                    })
                    .build(k)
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
    let go = Button::new(tr("Import"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .disabled(running && writing)
        .on_press(|s: &mut App| act(s, Action::ModpackImportConfirm))
        .build(k)
        .key("modpack-import-go");
    Dialog::new("modpack-import", tr("Import modpack"))
        .width(500.0)
        .fit()
        .open(true)
        .on_close(|s: &mut App| act(s, Action::ModpackImportCancel))
        .child(body)
        .footer(footer(
            ("modpack-import-cancel", Action::ModpackImportCancel),
            go,
            k,
        ))
        .build(k, layer);
}

pub fn overlay(s: &App, k: &Kit, layer: &mut Vec<El>) {
    if let Some(draft) = &s.modpack.export {
        export_dialog(draft, k, layer);
    }
    if let Some(shown) = &s.modpack.import {
        import_dialog(shown, s.live.running, k, layer);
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
