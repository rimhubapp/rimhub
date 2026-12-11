//! The editor's encoder section: whether FFmpeg is there, and the buttons to get it, find it
//! again or remove RimHub's copy. Every control is an `Action`.

use rune::{El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use super::cards::card;
use super::timelapse::note;
use super::{act, lucide};
use crate::app::{Action, App};
use crate::language::tr;
use crate::timelapse::ffmpeg::{self, Origin, Status};
use crate::tr;

fn small(label: String, key: &'static str, to: Action, k: &Kit) -> El {
    Button::new(label)
        .control_size(ControlSize::Small)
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
                        .variant(ButtonVariant::GhostMuted)
                        .control_size(ControlSize::Small)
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
                        .control_size(ControlSize::Small)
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
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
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

/// The section's card, for the editor's side column.
pub(super) fn encoder_card(s: &App, k: &Kit) -> El {
    card(
        "timelapse-encoder-card",
        tr("Video encoder"),
        None,
        ffmpeg_row(s, k),
        k,
    )
}
