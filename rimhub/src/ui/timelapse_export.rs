//! The editor's encoder section: whether FFmpeg is there, and the buttons to get it, find it
//! again or remove RimHub's copy. Every control is an `Action`.

use std::time::Duration;

use rune::{El, FileDialogOptions, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use super::cards::card;
use super::timelapse::note;
use super::timelapse_editor::{edit, pills};
use super::{act, lucide};
use crate::app::{Action, App};
use crate::language::tr;
use crate::timelapse::editor::Editor;
use crate::timelapse::export::{self, Done};
use crate::timelapse::ffmpeg::{self, Origin, Status};
use crate::timelapse::project::Format;
use crate::{tr, tr_n};

fn small(label: String, key: &'static str, to: Action, k: &Kit) -> El {
    Button::new(label)
        .control_size(ControlSize::Large)
        .on_press(move |s: &mut App| act(s, to.clone()))
        .build(k)
        .key(key)
}

/// A bar of `share` (0 to 1), as the preview preparation's.
pub(super) fn bar(key: &'static str, says: String, share: f32, k: &Kit) -> El {
    row()
        .key(key)
        .role("progressbar")
        .label(says)
        .grow(1.0)
        .h(6.0)
        .radius(3.0)
        .fill(k.c.layer_02)
        .child(
            el().w_frac(share.clamp(0.0, 1.0))
                .h_full()
                .radius(3.0)
                .fill(k.c.bg_accent),
        )
}

fn origin(from: Origin) -> &'static str {
    match from {
        Origin::Own => "RimHub's copy",
        Origin::Chosen => "The program you chose",
        Origin::Path => "Found on this computer",
    }
}

/// What the encoder is, and how to get one.
pub(super) fn ffmpeg_row(s: &App, k: &Kit) -> El {
    let f = &s.timelapse.ffmpeg;
    let mut body = col().key("timelapse-ffmpeg").w_full().gap(6.0);
    if let Some(getting) = &f.getting {
        let share = getting.share();
        let says = match share {
            Some(v) => tr!("Downloading FFmpeg {}%", (v * 100.0).round() as u32),
            None => tr("Downloading FFmpeg…").to_owned(),
        };
        return body
            .child(
                text(says.clone())
                    .key("timelapse-ffmpeg-says")
                    .font(k.ty.small)
                    .color(k.c.text_muted),
            )
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .child(bar(
                        "timelapse-ffmpeg-progress",
                        says,
                        share.unwrap_or(0.0),
                        k,
                    ))
                    .child(small(
                        tr("Cancel").into(),
                        "timelapse-ffmpeg-cancel",
                        Action::TimelapseFfmpegCancel,
                        k,
                    )),
            );
    }
    let mut buttons = row().w_full().gap(8.0).flex_wrap();
    match &f.status {
        Status::Unknown => {
            body = body.child(note(
                "timelapse-ffmpeg-says",
                tr("Looking for FFmpeg…").into(),
                k,
            ));
        }
        Status::Found(found) => {
            body = body
                .child(
                    text(tr!("FFmpeg {}", found.version))
                        .key("timelapse-ffmpeg-says")
                        .font(k.ty.small_medium)
                        .color(k.c.text_strong),
                )
                .child(note(
                    "timelapse-ffmpeg-where",
                    tr(origin(found.from)).into(),
                    k,
                ));
            if !found.h264 || !found.vp9 {
                let missing = match (found.h264, found.vp9) {
                    (false, false) => tr("This build has neither MP4 nor WebM encoders"),
                    (false, true) => tr("This build can't make MP4"),
                    _ => tr("This build can't make WebM"),
                };
                body = body.child(note("timelapse-ffmpeg-encoders", missing.into(), k));
            }
            if found.from == Origin::Own {
                buttons = buttons.child(
                    Button::new(tr("Remove FFmpeg"))
                        .icon(&lucide::TRASH)
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Large)
                        .on_press(|s: &mut App| act(s, Action::TimelapseFfmpegRemove))
                        .build(k)
                        .key("timelapse-ffmpeg-remove")
                        .help(tr("Deletes RimHub's copy only")),
                );
            }
        }
        Status::Missing => {
            body = body.child(note(
                "timelapse-ffmpeg-says",
                tr("FFmpeg isn't installed. MP4 and WebM need it; GIF works without it.").into(),
                k,
            ));
            if ffmpeg::can_download() {
                buttons = buttons.child(
                    Button::new(tr("Get FFmpeg"))
                        .icon(&lucide::DOWNLOAD)
                        .control_size(ControlSize::Large)
                        .on_press(|s: &mut App| act(s, Action::TimelapseFfmpegGet))
                        .build(k)
                        .key("timelapse-ffmpeg-get")
                        .help(tr(
                            "Downloads a checked copy of FFmpeg for RimHub only (about 190 MB)",
                        )),
                );
            } else {
                body = body
                    .child(note(
                        "timelapse-ffmpeg-install",
                        tr("Install it with this command, then find it again:").into(),
                        k,
                    ))
                    .child(
                        text(ffmpeg::install_command())
                            .key("timelapse-ffmpeg-command")
                            .font(k.ty.small_medium)
                            .color(k.c.text_strong),
                    );
            }
        }
    }
    buttons = buttons.child(
        Button::new(tr("Find again"))
            .icon(&lucide::REFRESH)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press(|s: &mut App| act(s, Action::TimelapseFfmpegFind))
            .build(k)
            .key("timelapse-ffmpeg-find"),
    );
    if let Some(error) = &f.error {
        body = body.child(
            text(error.clone())
                .key("timelapse-ffmpeg-error")
                .font(k.ty.small)
                .color(k.c.danger.fg)
                .wrap(),
        );
    }
    body.child(buttons)
}

/// "2 min" or "40 s": a time left, rounded up so it doesn't promise too much.
fn span(d: Duration) -> String {
    let s = d.as_secs() + 1;
    match s {
        0..=59 => tr!("{} s", s),
        s => tr!("{} min", s.div_ceil(60)),
    }
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The export section: format, where it goes, the encoder, and the run (or its result).
pub(super) fn export_card(s: &App, ed: &Editor, k: &Kit) -> El {
    let x = &s.timelapse.export;
    let format = ed.project.format;
    let formats = [Format::Mp4, Format::Webm, Format::Gif]
        .into_iter()
        .map(|f| {
            let name = match f {
                Format::Mp4 => "MP4",
                Format::Webm => "WebM",
                Format::Gif => "GIF",
            };
            (
                export::extension(f).to_owned(),
                name.to_owned(),
                format == f,
                edit(move |e| e.format = Some(f)),
            )
        })
        .collect();
    let mut body = col()
        .gap(8.0)
        .child(pills("export-format", tr("Format").into(), formats, k));
    if format == Format::Gif {
        body = body.child(note(
            "timelapse-export-gif-note",
            tr("GIFs are at most 720p and 600 pictures, so they stay small enough to share.")
                .into(),
            k,
        ));
    }
    let chosen = s.settings.prefs.video_folder.is_some();
    let folder = export::folder(s);
    let mut where_ = row().w_full().gap(8.0).flex_wrap().child(
        Button::new(tr("Choose folder…"))
            .icon(&lucide::FOLDER)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press_tx(|_: &mut App, tx: &mut Tx| {
                let options = FileDialogOptions {
                    title: tr("Choose the folder for videos").into(),
                    ..FileDialogOptions::new()
                };
                tx.open_folder(options, |s: &mut App, picked, _: &mut Tx| {
                    if let Ok(Some(path)) = picked {
                        act(
                            s,
                            Action::TimelapseOut {
                                path: Some(path.display().to_string()),
                            },
                        );
                    }
                });
            })
            .build(k)
            .key("timelapse-export-choose-folder"),
    );
    if chosen {
        where_ = where_.child(
            Button::new(tr("Use RimHub's folder"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Large)
                .on_press(|s: &mut App| act(s, Action::TimelapseOut { path: None }))
                .build(k)
                .key("timelapse-export-default-folder"),
        );
    }
    body = body
        .child(note("timelapse-export-saved-to", tr("Saved to").into(), k))
        .child(
            text(folder.display().to_string())
                .key("timelapse-export-folder")
                .font(k.ty.small)
                .color(k.c.text_strong)
                .wrap(),
        )
        .child(where_)
        .child(ffmpeg_row(s, k));
    if let Some(run) = &x.running {
        let p = &run.progress;
        let says = match p.eta() {
            Some(eta) => tr!(
                "Picture {} of {}, about {} left",
                p.done(),
                p.total(),
                span(eta)
            ),
            None => tr!("Picture {} of {}", p.done(), p.total()),
        };
        body = body
            .child(
                text(says.clone())
                    .key("timelapse-export-says")
                    .font(k.ty.small)
                    .color(k.c.text_muted)
                    .wrap(),
            )
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .child(bar("timelapse-export-progress", says, p.share(), k))
                    .child(small(
                        tr("Cancel").into(),
                        "timelapse-export-cancel",
                        Action::TimelapseExportCancel,
                        k,
                    )),
            );
    } else {
        body = body.child(
            Button::new(tr("Make the video"))
                .icon(&lucide::DOWNLOAD)
                .variant(ButtonVariant::Submit)
                .on_press(|s: &mut App| act(s, Action::TimelapseExport))
                .build(k)
                .key("timelapse-export-go"),
        );
    }
    match &x.done {
        Some(Done::Made { made, skipped }) => {
            let mut done = col().key("timelapse-export-done").w_full().gap(6.0).child(
                text(tr!("Saved {}", file_name(&made.path)))
                    .key("timelapse-export-saved")
                    .font(k.ty.small_medium)
                    .color(k.c.text_strong)
                    .wrap(),
            );
            if *skipped > 0 {
                done = done.child(note(
                    "timelapse-export-skipped",
                    tr_n!(
                        *skipped,
                        "{} picture couldn't be read and was left out",
                        "{} pictures couldn't be read and were left out"
                    ),
                    k,
                ));
            }
            body = body.child(
                done.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .flex_wrap()
                        .child(
                            Button::new(tr("Open file"))
                                .icon(&lucide::EXTERNAL)
                                .control_size(ControlSize::Large)
                                .on_press(|s: &mut App| act(s, Action::TimelapseMadeOpen))
                                .build(k)
                                .key("timelapse-export-open"),
                        )
                        .child(
                            Button::new(tr("Show in folder"))
                                .icon(&lucide::FOLDER)
                                .variant(ButtonVariant::Neutral)
                                .control_size(ControlSize::Large)
                                .on_press(|s: &mut App| act(s, Action::TimelapseMadeShow))
                                .build(k)
                                .key("timelapse-export-show"),
                        ),
                ),
            );
        }
        Some(Done::Stopped) => {
            body = body.child(note(
                "timelapse-export-stopped",
                tr("Stopped. Nothing was kept.").into(),
                k,
            ));
        }
        Some(Done::Failed(why)) => {
            body = body.child(
                text(why.clone())
                    .key("timelapse-export-error")
                    .font(k.ty.small)
                    .color(k.c.danger.fg)
                    .wrap(),
            );
        }
        None => {}
    }
    if let Some(warning) = &x.warning {
        body = body.child(note("timelapse-export-warning", warning.clone(), k));
    }
    if let Some(said) = &x.said {
        body = body.child(note("timelapse-export-said", said.clone(), k));
    }
    let resolution = (!ed.sel.play.is_empty()).then(|| {
        let (w, h) = export::dimensions(ed);
        text(format!("{w} \u{d7} {h} px"))
            .key("timelapse-export-resolution")
            .font(k.ty.small_medium)
            .color(k.c.text_muted)
    });
    card(
        "timelapse-export-card",
        tr("Make the video"),
        resolution,
        body,
        k,
    )
}
