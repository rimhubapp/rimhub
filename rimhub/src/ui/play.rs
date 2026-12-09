//! Before playing: the "Before you play" popup, the offer after the game emptied its list, the
//! "Running" mark in the status bar, and Settings' Play section (how the game starts, and with
//! which launch arguments). The behaviour is `before_play`'s; this only draws it.

use crate::language::tr;
use crate::tr_n;
use rune::{El, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, SegmentedControl, TextInput};

use super::{act, lucide, settings};
use crate::app::{Action, App};

/// One way out of the popup, as wide as the popup.
fn way(label: String, variant: ButtonVariant, action: Action) -> Button {
    Button::new(label)
        .variant(variant)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut App| act(s, action.clone()))
}

pub fn overlay(s: &App, k: &Kit, layer: &mut Vec<El>) {
    if !s.play.open {
        return;
    }
    let way_in = s.in_the_way();
    let lines = way_in.lines().into_iter().enumerate().map(|(at, said)| {
        row()
            .key(format!("before-play-way-{at}"))
            .w_full()
            .gap(8.0)
            .child(
                // The dot is level with the first line of text.
                col()
                    .h(18.0)
                    .center_y()
                    .child(el().size(7.0, 7.0).radius(3.5).fill(k.c.warning.fg)),
            )
            .child(
                text(said)
                    .font(k.ty.ui)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
    });
    let button = |key: &'static str, b: Button| b.build(k).key(key).w_full();
    let save = way_in.unsaved.then(|| {
        button(
            "before-play-save",
            way(
                tr("Save and play").into(),
                ButtonVariant::Submit,
                Action::PlaySave,
            ),
        )
    });
    // Sort is offered when one is on show, and when a problem may be an order's: Sort shows
    // what it would change before anything does.
    let sort = (way_in.sort.is_some() || way_in.errors > 0).then(|| {
        button(
            "before-play-sort",
            way(
                tr("Sort first").into(),
                ButtonVariant::Neutral,
                Action::PlaySort,
            )
            .icon(&lucide::SORT),
        )
        .help(tr(
            "Shows the order the rules ask for, to keep or discard. Nothing is written before Save.",
        ))
    });
    let problems = (way_in.errors > 0).then(|| {
        button(
            "before-play-problems",
            way(
                tr("Show the problems").into(),
                ButtonVariant::Neutral,
                Action::PlayProblems,
            ),
        )
    });
    let hunt = s.hunt.is_none().then(|| {
        button(
            "before-play-hunt",
            way(
                tr("Find the broken mod").into(),
                ButtonVariant::Neutral,
                Action::HuntStart,
            )
            .icon(&lucide::SEARCH),
        )
    });
    let anyway = button(
        "before-play-anyway",
        way(
            if way_in.unsaved {
                tr("Play with the saved list").into()
            } else {
                tr("Play anyway").into()
            },
            ButtonVariant::Neutral,
            Action::PlayForce,
        ),
    );
    let body = col()
        .key("before-play")
        .w_full()
        .gap(8.0)
        .px(18.0)
        .pt(14.0)
        .pb(16.0)
        .children(lines)
        .child(
            col()
                .key("before-play-ways")
                .w_full()
                .gap(6.0)
                .mt(4.0)
                .children(save)
                .children(sort)
                .children(problems)
                .children(hunt)
                .child(anyway),
        );
    Dialog::new("before-play-dialog", tr("Before you play"))
        .width(380.0)
        .fit()
        .open(true)
        .on_close(|s: &mut App| act(s, Action::PlayClose))
        .child(body)
        .build(k, layer);
}

/// A strip under the top bar when the game has emptied its list of mods, as it does on its first
/// start on a new version: take back the list its last launch had, or keep the file's.
pub fn reset_offer(s: &App, k: &Kit) -> Option<El> {
    let ids = s.live.reset.as_ref()?;
    let tone = k.c.warning.fg;
    let said = tr_n!(
        ids.len(),
        "The game emptied its list of mods, as it does on a new version. The last launch had {} mod.",
        "The game emptied its list of mods, as it does on a new version. The last launch had {} mods."
    );
    let use_last = Button::new(tr("Use that list"))
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Small)
        .on_press(|s: &mut App| act(s, Action::GameResetUseLast))
        .build(k)
        .key("reset-use-last");
    let use_file = Button::new(tr("Use the file's"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .on_press(|s: &mut App| act(s, Action::GameResetUseFile))
        .build(k)
        .key("reset-use-file");
    Some(
        row()
            .key("game-reset")
            .w_full()
            .px(16.0)
            .py(8.0)
            .gap(16.0)
            .flex_wrap()
            .center_y()
            .fill(tone.alpha(0.12))
            .border_sides([0.0, 0.0, 1.0, 0.0], tone.alpha(0.45))
            .child(el().w(3.0).h(28.0).radius(2.0).fill(tone))
            .child(
                text(said)
                    .key("game-reset-said")
                    .font(k.ty.ui)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(row().gap(6.0).center_y().child(use_last).child(use_file)),
    )
}

/// "Running", with a green dot, while RimWorld is: the game reads the list only as it starts.
pub fn running(s: &App, k: &Kit) -> Option<El> {
    s.live.running.then(|| {
        row()
            .key("status-running")
            .role("status")
            .label(tr("Running"))
            .gap(6.0)
            .center_y()
            .child(el().size(7.0, 7.0).radius(3.5).fill(k.c.success.fg))
            .child(
                text(tr("Running"))
                    .font(k.ty.small_medium)
                    .color(k.c.success.fg),
            )
            .help(tr(
                "RimWorld is running. It reads the list of mods only when it starts.",
            ))
    })
}

/// Settings' Play section: how Play starts the game, and what it gives it.
pub fn settings(s: &App, k: &Kit) -> El {
    let prefs = &s.settings.prefs;
    let ways = [tr("Through Steam").to_owned(), tr("Directly").to_owned()];
    let sandboxed = rimstack_core::base::sandbox::sandboxed();
    let (how, why) = if sandboxed {
        // A Flatpak runs the game in a sandbox of its own, so only Steam can start it outside.
        (
            row().key("settings-launch").child(
                text(tr("Through Steam"))
                    .font(k.ty.ui)
                    .color(k.c.text_strong),
            ),
            tr(
                "A Flatpak runs the game in a sandbox of its own, so Play asks Steam to start it outside.",
            ),
        )
    } else {
        (
            SegmentedControl::new(&ways, Some(usize::from(prefs.launch_directly)))
                .label(tr("Play starts the game"))
                .fit()
                .on_pick(|s: &mut App, i, _: &mut Tx| act(s, Action::LaunchDirectly { on: i == 1 }))
                .build(k)
                .key("settings-launch"),
            tr("Directly runs the game's own program from its folder, for a copy not from Steam."),
        )
    };
    let arguments = TextInput::new(&s.play.arguments)
        .placeholder(tr("None"))
        .label(tr("Launch arguments"))
        .width(None)
        .on_edit(|s: &mut App| &mut s.play.arguments)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.play.arguments.text.clone();
            act(s, Action::LaunchArguments { text });
        })
        .build(k)
        .key("settings-launch-arguments")
        .help(tr(
            "Given to the game when Play starts it, as in Steam's own launch options: -logfile, -popupwindow, -savedatafolder=…",
        ));
    settings::section(tr("Play"), &lucide::PLAY, k)
        .child(settings::setting_row(
            tr("Play starts the game").into(),
            why,
            how,
            k,
        ))
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text(tr("Launch arguments"))
                        .font(k.ty.small_medium)
                        .color(k.c.text_muted),
                )
                .child(arguments)
                .child(settings::hint(
                    tr("Given to the game when Play starts it, as in Steam's own launch options: -logfile, -popupwindow, -savedatafolder=…")
                        .into(),
                    k,
                )),
        )
}
