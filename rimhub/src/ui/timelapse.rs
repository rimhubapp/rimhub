//! The Timelapse screen: Progress Renderer (get it, turn it on), then, in later steps, its setup
//! and the colonies it has made pictures of. One card per job, one next action per state.

use rune::{El, ScrollSpec, col, row, text};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Kit, ScrollBar};

use super::cards::card;
use super::{act, lucide};
use crate::app::{Action, App};
use crate::language::tr;
use crate::timelapse::detect::{self, Fit, Found, Pr};
use crate::tr;

/// The column's widest: a readable measure, centred.
const COLUMN: f32 = 720.0;

fn note(key: &str, says: String, k: &Kit) -> El {
    text(says)
        .key(key.to_owned())
        .font(k.ty.small)
        .color(k.c.text_muted)
        .wrap()
}

pub fn body(s: &App, k: &Kit) -> El {
    let pr = detect::pr(s);
    let column = col()
        .key("timelapse-column")
        .w_full()
        .max_w(COLUMN)
        .gap(12.0)
        .child(
            col()
                .gap(2.0)
                .child(
                    text(tr("Timelapse"))
                        .key("timelapse-heading")
                        .font(k.ty.body_medium)
                        .color(k.c.text_strong),
                )
                .child(note(
                    "timelapse-blurb",
                    tr("Pictures of your colony as you play, and a video when you're done.").into(),
                    k,
                )),
        )
        .child(pr_card(&pr, s, k))
        .child(mention(k));
    col()
        .key("timelapse")
        .w_full()
        .h_full()
        .min_h(0.0)
        .items_center()
        .px(24.0)
        .py(16.0)
        .scroll(ScrollSpec::default())
        .child(column)
        .scroll_bar(k)
}

fn pr_card(pr: &Pr, s: &App, k: &Kit) -> El {
    let (variant, state) = match pr {
        Pr::Missing | Pr::Original { .. } => (BadgeVariant::Warning, tr("Not installed")),
        Pr::Off(_) => (BadgeVariant::Warning, tr("Off")),
        Pr::On(_) => (BadgeVariant::Success, tr("On")),
    };
    let badge = Badge::new(state)
        .variant(variant)
        .build(k)
        .key("timelapse-pr-state");
    let body = match pr {
        Pr::Missing => get(
            tr("Progress Renderer takes a picture of your colony as you play. RimHub turns the pictures into a video afterwards, with the game closed.").into(),
            None,
            k,
        ),
        Pr::Original { name, .. } => get(
            tr!(
                "{} is installed, but it's outdated. The current Progress Renderer works on newer versions of the game.",
                name
            ),
            None,
            k,
        ),
        Pr::Off(found) => off(found, k),
        Pr::On(found) => on(found, s, k),
    };
    card(
        "timelapse-pr",
        tr("Progress Renderer"),
        Some(badge),
        body,
        k,
    )
}

/// Not there: what it does, and the one button.
fn get(says: String, extra: Option<El>, k: &Kit) -> El {
    col()
        .gap(10.0)
        .child(note("timelapse-pr-says", says, k))
        .children(extra)
        .child(
            row().child(
                Button::new(tr("Get Progress Renderer"))
                    .icon(&lucide::DOWNLOAD)
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut App| act(s, Action::TimelapseGet))
                    .build(k)
                    .key("timelapse-get-pr")
                    .help(tr(
                        "Queues it on Downloads, with Harmony, which it needs. Press Download there.",
                    )),
            ),
        )
        .child(note(
            "timelapse-pr-needs",
            tr("It needs Harmony, which is queued with it.").into(),
            k,
        ))
}

/// Installed, not in the load order.
fn off(found: &Found, k: &Kit) -> El {
    let uid = found.uid;
    col()
        .gap(10.0)
        .child(note(
            "timelapse-pr-says",
            tr!(
                "{} is installed but isn't in your load order. Turn it on in the Active list, then save, and it will take pictures as you play.",
                found.name
            ),
            k,
        ))
        .child(
            row().child(
                Button::new(tr("Show it"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::Select {
                                name: format!("#{uid}"),
                            },
                        )
                    })
                    .build(k)
                    .key("timelapse-show-pr")
                    .help(tr("Select it in the mod lists")),
            ),
        )
}

/// On: where it stands for this game version.
fn on(found: &Found, s: &App, k: &Kit) -> El {
    let fit = match &found.fit {
        Fit::Lists(v) => tr!("Lists RimWorld {}", v),
        Fit::Older(v) => tr!(
            "Lists RimWorld {} at most; the game is {}",
            v,
            s.mods.current_game()
        ),
        Fit::Unknown => tr("Doesn't list a RimWorld version").into(),
    };
    col().gap(6.0).child(note(
        "timelapse-pr-says",
        format!("{} · {}", found.name, fit),
        k,
    ))
}

/// The one line about Timelapse 2026.
fn mention(k: &Kit) -> El {
    let url = format!(
        "https://steamcommunity.com/sharedfiles/filedetails/?id={}",
        detect::TIMELAPSE_2026_ID
    );
    row().child(
        Button::new(tr("Build a timelapse in-game with Timelapse 2026"))
            .icon(&lucide::EXTERNAL)
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| act(s, Action::OpenLink { url: url.clone() }))
            .build(k)
            .key("timelapse-mention-2026")
            .help(tr("Opens its Workshop page")),
    )
}
