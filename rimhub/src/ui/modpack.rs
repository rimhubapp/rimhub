//! The modpack dialogs: what goes into an export (its settings files, ticked), and the preview
//! of an import (the list, the mods that aren't installed, the settings files that would
//! change). They build actions; the logic is in `crate::modpack::flow`.

use crate::language::tr;
use crate::modpack::Source;
use crate::modpack::flow::{Draft, Missing, Preview, Status, queued_message};
use crate::{tr, tr_n};
use rune::{El, FileDialogOptions, GrowthSpec, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Checkbox, ControlSize, Dialog, Kit};

use super::act;
use crate::app::{Action, App};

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

/// The mods of the load order, each with a tick, over the settings files.
fn mods_section(s: &App, draft: &Draft, k: &Kit) -> El {
    let height = k.text_size(28.0);
    let n = draft.picks.len();
    let kit = k.clone();
    let list = col()
        .key("modpack-export-mod-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((s.modpack.revision, s.settings.prefs.language.as_deref()))
        .virtual_rows(
            n,
            height,
            |_: &App, i| i.to_string().into(),
            move |s: &App, i| match s.modpack.export.as_ref().and_then(|d| d.picks.get(i)) {
                Some(m) => {
                    let name = format!("#{}", m.uid);
                    el().w_full().h(height).child(
                        checkbox(
                            Checkbox::new(m.on).on_toggle(move |s: &mut App| {
                                act(s, Action::ModpackExportMod { name: name.clone() })
                            }),
                            m.name.clone(),
                            &kit,
                        )
                        .key(format!("modpack-export-mod-{}", m.uid)),
                    )
                }
                None => el().h(height),
            },
        );
    let small = |label: String, key: &str, all: bool| {
        Button::new(label)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| act(s, Action::ModpackExportMods { all }))
            .build(k)
            .key(key.to_owned())
    };
    col()
        .w_full()
        .gap(6.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(line(tr("Mods").into(), k))
                .child(
                    quiet(tr!("{} of {}", draft.mods_on(), n), k).key("modpack-export-mods-count"),
                )
                .child(el().grow(1.0))
                .child(small(tr("All").into(), "modpack-export-mods-all", true))
                .child(small(tr("None").into(), "modpack-export-mods-none", false)),
        )
        .child(
            scroller("modpack-export-mods", k)
                .h((height * n as f32 + 18.0).min(220.0))
                .child(list),
        )
}

fn export_dialog(s: &App, draft: &Draft, k: &Kit, layer: &mut Vec<El>) {
    let mut body = col()
        .key("modpack-export-body")
        .w_full()
        .gap(10.0)
        .px(18.0)
        .pt(14.0)
        .pb(6.0)
        .child(line(
            crate::tr_count!(
                draft.picks.len(),
                "{}: {} mod in the load order. The pack lists it and where to get it; the mod itself isn't in it.",
                "{}: {} mods in the load order. The pack lists them and where to get them; the mods themselves aren't in it.",
                draft.name,
                draft.picks.len()
            ),
            k,
        ))
        .child(mods_section(s, draft, k));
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
                checkbox(
                    Checkbox::new(f.on)
                        .disabled(draft.file_locked(f))
                        .on_toggle(move |s: &mut App| {
                            act(s, Action::ModpackExportToggle { file: file.clone() })
                        }),
                    format!("{} · {} · {}{}", f.mod_name, f.file, size(f.bytes), off),
                    k,
                )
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
            line(
                tr_n!(
                    n,
                    "{} mod isn't installed: get it before using the list",
                    "{} mods aren't installed: get them before using the list"
                ),
                k,
            )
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
                .child(
                    Button::new(tr_n!(checked, "Get {} mod", "Get {} mods"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .disabled(checked == 0)
                        .on_press(|s: &mut App| act(s, Action::ModpackGetMissing))
                        .build(k)
                        .key("modpack-import-get-missing"),
                )
                .child(
                    Button::new(tr("Copy links"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .disabled(!shown.missing.iter().any(Missing::usable))
                        .on_press(|s: &mut App| act(s, Action::ModpackCopyLinks))
                        .build(k)
                        .key("modpack-import-copy-links"),
                ),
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
                    format!("{} · {}", f.mod_name, status),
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
        export_dialog(s, draft, k, layer);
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
