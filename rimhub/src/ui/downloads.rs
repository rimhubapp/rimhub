//! The Downloads panel: the paste box, what the paste was understood as, and the queue.

use crate::language::tr;
use crate::tr;
use std::borrow::Cow;

use rune::{El, GrowthSpec, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Kit, Progress, ScrollBar as _,
    TextArea,
};

use super::{act, plural, surfaces};
use crate::app::{Action, App};
use crate::downloads::{Entry, Kind, Pasted, Standing, State};
use crate::layout::Screen;
use crate::model::Side;

const ROW: f32 = 48.0;

/// The title bar's count: what's left to do, or how many rows there are.
pub fn count(s: &App) -> Option<String> {
    let d = &s.downloads;
    if d.entries.is_empty() {
        return None;
    }
    let left = d.count(|st| !st.finished());
    Some(match left {
        0 => tr!("{} finished", d.entries.len()),
        n => tr!("{} to go", n),
    })
}

pub fn body(s: &App, k: &Kit) -> El {
    let sf = surfaces();
    let stage = col()
        .key("downloads-top")
        .w_frac(0.38)
        .min_w(300.0)
        .max_w(440.0)
        .h_full()
        .min_h(0.0)
        .padding(14.0)
        .gap(10.0)
        .fill(sf.panel)
        .border_sides([0.0, 1.0, 0.0, 0.0], k.c.border_weak)
        .child(
            col()
                .gap(2.0)
                .child(
                    text(tr("ADD MODS"))
                        .font(k.ty.text_xsmall_medium)
                        .color(k.c.text_muted),
                )
                .child(
                    text(tr("Workshop links, IDs, collections, or Git URLs"))
                        .font(k.ty.small)
                        .color(k.c.text_faint),
                ),
        )
        .child(paste_box(s, k))
        .children(understood(s, k))
        .child(start_row(s, k));
    let split = row()
        .w_full()
        .max_w(1280.0)
        .grow(1.0)
        .min_h(0.0)
        .fill(sf.win)
        .border_sides([0.0, 1.0, 0.0, 1.0], k.c.border_weak)
        .child(stage)
        .child(queue(s, k));
    col()
        .key("downloads")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .fill(sf.win)
        .child(split)
}

fn paste_box(s: &App, k: &Kit) -> El {
    TextArea::new(&s.downloads.paste)
        .placeholder(tr("Paste Workshop links, IDs, collections, or Git links…"))
        .label(tr("Links to download"))
        .rows(4)
        .width(None)
        .on_edit(|s: &mut App| &mut s.downloads.paste)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.downloads.paste.text.clone();
            act(s, Action::DownloadsPaste { text });
        })
        .build(k)
        .key("downloads-paste")
}

/// One line per pasted link: its kind, what Steam calls it, and whether it's new.
fn understood(s: &App, k: &Kit) -> Option<El> {
    let d = &s.downloads;
    if d.pasted.is_empty() && d.not_understood.is_empty() {
        return None;
    }
    let lines = d
        .pasted
        .iter()
        .enumerate()
        .take(30)
        .fold(col().gap(2.0), |c, (i, p)| c.child(pasted_line(i, p, k)));
    let more = d.pasted.len().saturating_sub(30);
    Some(
        col()
            .key("downloads-understood")
            .role("list")
            .label(tr("What the paste was understood as"))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .max_h(260.0)
            .gap(4.0)
            .scroll(ScrollSpec::default())
            .child(lines)
            .children((more > 0).then(|| {
                text(tr!("and {} more", more))
                    .font(k.ty.small)
                    .color(k.c.text_faint)
            }))
            .children((!d.not_understood.is_empty()).then(|| {
                text(tr!(
                    "Not a link: {}",
                    d.not_understood
                        .iter()
                        .take(6)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
                .key("downloads-not-understood")
                .font(k.ty.small)
                .color(k.c.warning.fg)
                .wrap()
            }))
            .children(d.look_up_error.as_ref().map(|why| {
                text(tr!("Steam didn't say what these are: {}", why))
                    .key("downloads-look-up-error")
                    .font(k.ty.small)
                    .color(k.c.text_faint)
                    .wrap()
            }))
            .children(d.is_looking_up().then(|| {
                text(tr("Asking Steam what these are…"))
                    .key("downloads-looking-up")
                    .font(k.ty.small)
                    .color(k.c.text_faint)
            })),
    )
}

fn pasted_line(i: usize, p: &Pasted, k: &Kit) -> El {
    let title = match (&p.title, p.children) {
        (Some(t), Some(n)) => format!("{t} · {n} mod{}", plural(n)),
        (Some(t), None) => t.clone(),
        (None, _) => p.shown_source(),
    };
    let standing = Badge::new(p.standing.label())
        .variant(match p.standing {
            Standing::New => BadgeVariant::Success,
            Standing::Unknown => BadgeVariant::Danger,
            Standing::Installed | Standing::Queued => BadgeVariant::Subtle,
            Standing::Repeated => BadgeVariant::Warning,
        })
        .build(k);
    let faded = p.standing != Standing::New;
    row()
        .key(format!("downloads-pasted-{i}"))
        .role("listitem")
        .label(tr!("{}: {}, {}", p.kind.label(), title, p.standing.label()))
        .w_full()
        .h(24.0)
        .gap(8.0)
        .center_y()
        .child(kind_tag(p.kind, k))
        .child(
            text(title)
                .font(k.ty.ui)
                .color(if faded { k.c.text_faint } else { k.c.text_base })
                .shrink()
                .truncate(),
        )
        .child(el().grow(1.0))
        .child(standing)
}

fn kind_tag(kind: Kind, k: &Kit) -> El {
    let tag = text(kind.label())
        .font(k.ty.text_xsmall_medium)
        .color(match kind {
            Kind::Git => k.c.warning.fg,
            Kind::Collection => k.c.text_accent,
            Kind::Unsubscribe => k.c.danger.fg,
            _ => k.c.text_muted,
        });
    if kind == Kind::Unsubscribe {
        tag
    } else {
        tag.w(72.0).truncate()
    }
}

fn start_row(s: &App, k: &Kit) -> El {
    let d = &s.downloads;
    let new = d
        .pasted
        .iter()
        .filter(|p| p.standing == Standing::New)
        .count();
    let waiting = d.count(|st| *st == State::Queued);
    let (label, says) = match (new, waiting, d.is_busy()) {
        (0, 0, _) => ("Download", tr("Nothing new to download yet").to_string()),
        (0, n, true) => ("Download", tr!("{} waiting", n)),
        (0, n, false) => ("Resume", tr!("{} waiting from last time", n)),
        (n, _, _) => ("Download", format!("{n} new link{} to download", plural(n))),
    };
    row()
        .key("downloads-start-row")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(says)
                .key("downloads-summary")
                .font(k.ty.small)
                .color(k.c.text_muted)
                .shrink()
                .truncate(),
        )
        .child(el().grow(1.0))
        .child(
            Button::new(label)
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Small)
                .disabled(new == 0 && (waiting == 0 || d.is_busy()))
                .on_press(|s: &mut App| act(s, Action::DownloadsStart))
                .build(k)
                .key("downloads-start"),
        )
}

fn queue(s: &App, k: &Kit) -> El {
    let d = &s.downloads;
    let finished = d.count(|st| matches!(st, State::Done | State::Cancelled));
    let heading = row()
        .key("downloads-queue-head")
        .w_full()
        .h(36.0)
        .px(14.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(
            text(tr("QUEUE"))
                .font(k.ty.text_xsmall_medium)
                .color(k.c.text_muted),
        )
        .child(
            text(d.entries.len().to_string())
                .font(k.ty.text_xsmall)
                .color(k.c.text_faint),
        )
        .child(el().grow(1.0))
        .child(
            Button::new(tr("Clear finished"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .disabled(finished == 0)
                .on_press(|s: &mut App| act(s, Action::DownloadsClearFinished))
                .build(k)
                .key("downloads-clear"),
        );
    if d.entries.is_empty() {
        return col().w_full().grow(1.0).min_h(0.0).child(heading).child(
            col().w_full().grow(1.0).center().padding(16.0).child(
                text(tr("Downloads show here, with how far each one is"))
                    .key("downloads-empty")
                    .font(k.ty.ui)
                    .color(k.c.text_faint),
            ),
        );
    }
    let kit = k.clone();
    let rows = col()
        .key("downloads-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((d.revision, s.settings.prefs.language.as_deref()))
        .virtual_rows(
            d.entries.len(),
            ROW,
            |s: &App, i| {
                Cow::Owned(match s.downloads.entries.get(i) {
                    Some(e) => format!("download-{}", e.id),
                    None => format!("download-gone-{i}"),
                })
            },
            move |s: &App, i| match s.downloads.entries.get(i) {
                Some(e) => entry_row(s, e, &kit),
                None => el().h(ROW),
            },
        );
    col().w_full().grow(1.0).min_h(0.0).child(heading).child(
        col()
            .key("downloads-queue")
            .role("list")
            .label(tr("Download queue"))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(rows)
            .scroll_bar(k),
    )
}

fn entry_row(s: &App, e: &Entry, k: &Kit) -> El {
    let id = e.id;
    let (tone, line) = match &e.state {
        State::Failed { why } => (k.c.danger.fg, why.clone()),
        State::Done if e.kind == Kind::Unsubscribe => (k.c.success.fg, e.note.clone()),
        State::Done if e.kind != Kind::Collection => (
            k.c.success.fg,
            if e.note.is_empty() {
                tr("Among the inactive mods").into()
            } else {
                e.note.clone()
            },
        ),
        State::Cancelled => (k.c.text_faint, tr("Cancelled").into()),
        _ => (
            k.c.text_faint,
            if e.note.is_empty() {
                source_line(e)
            } else {
                e.note.clone()
            },
        ),
    };
    let installed = (e.state == State::Done
        && !matches!(e.kind, Kind::Collection | Kind::Unsubscribe))
    .then(|| {
        let uid = (!e.package_id.is_empty())
            .then(|| s.find(&e.package_id))
            .flatten()
            .or_else(|| s.find(&e.title))?;
        let side = s.mods.place(uid).map(|(side, _)| side)?;
        let name = s.mods.get(uid)?.name.clone();
        Some((side, name))
    })
    .flatten();
    let activate_btn = installed.as_ref().and_then(|(side, name)| {
        (*side == Side::Inactive).then(|| {
            let name = name.clone();
            Button::new(tr("Activate"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| act(s, Action::Activate { name: name.clone() }))
                .build(k)
                .key(format!("download-{id}-activate"))
        })
    });
    let show_btn = installed.map(|(_, name)| {
        Button::new(tr("Show"))
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| {
                act(s, Action::Select { name: name.clone() });
                act(
                    s,
                    Action::Screen {
                        screen: Screen::Mods,
                    },
                );
            })
            .build(k)
            .key(format!("download-{id}-show"))
    });
    let status: El = match &e.state {
        State::Downloading { progress } => col()
            .w(120.0)
            .gap(3.0)
            .child(
                text(match progress {
                    Some(p) => format!("Downloading {:.0}%", p * 100.0),
                    None => tr("Downloading").into(),
                })
                .font(k.ty.text_xsmall)
                .color(k.c.text_accent),
            )
            .child(
                Progress::new(*progress)
                    .build(k)
                    .label(tr("Download progress")),
            ),
        st => Badge::new(tr(st.label()))
            .variant(match st {
                State::Done => BadgeVariant::Success,
                State::Failed { .. } => BadgeVariant::Danger,
                State::Resolving | State::Installing | State::Unsubscribing | State::Tidying => {
                    BadgeVariant::Accent
                }
                _ => BadgeVariant::Subtle,
            })
            .build(k),
    };
    let button = match &e.state {
        State::Failed { .. } | State::Cancelled => Some(
            Button::new(tr("Retry"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| act(s, Action::DownloadsRetry { id }))
                .build(k)
                .key(format!("download-{id}-retry")),
        ),
        _ => None,
    };
    let (cancel_label, cancel_help) = match (e.state.finished(), e.kind) {
        (true, _) => ("Remove", "Take it off the list"),
        (false, Kind::Unsubscribe) => ("Cancel", "Keep this subscription"),
        (false, _) => ("Cancel", "Stop this download"),
    };
    let cancel = Button::new(tr(cancel_label))
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        // Steam can't be stopped once asked.
        .disabled(e.kind == Kind::Unsubscribe && e.state.running())
        .on_press(move |s: &mut App| act(s, Action::DownloadsCancel { id }))
        .build(k)
        .key(format!("download-{id}-cancel"))
        .help(tr(cancel_help));
    row()
        .key(format!("download-{id}"))
        .role("listitem")
        .label(tr!("{}: {}. {}", e.title, e.state.label(), line))
        .w_full()
        .h(ROW)
        .pl(if e.from.is_some() { 28.0 } else { 14.0 })
        .pr(10.0)
        .gap(10.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak.alpha(0.5))
        .hover(k.c.hover)
        .child(
            col()
                .gap(2.0)
                .shrink()
                .grow(1.0)
                .min_w(0.0)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(kind_tag(e.kind, k).w(64.0))
                        .child(
                            text(e.title.clone())
                                .font(k.ty.ui)
                                .color(k.c.text_base)
                                .shrink()
                                .truncate(),
                        ),
                )
                .child(
                    text(line)
                        .key(format!("download-{id}-line"))
                        .font(k.ty.small)
                        .color(tone)
                        .truncate(),
                ),
        )
        .child(status)
        .children(activate_btn)
        .children(show_btn)
        .children(button)
        .child(cancel)
}

fn source_line(e: &Entry) -> String {
    let size = e.size.map(|b| format!(" · {}", megabytes(b)));
    match e.kind {
        Kind::Git => e.source.clone(),
        _ => tr!("Workshop #{}{}", e.source, size.unwrap_or_default()),
    }
}

fn megabytes(bytes: u64) -> String {
    match bytes as f64 / 1_000_000.0 {
        mb if mb < 1.0 => format!("{:.0} KB", bytes as f64 / 1_000.0),
        mb if mb < 100.0 => format!("{mb:.1} MB"),
        mb => format!("{mb:.0} MB"),
    }
}
