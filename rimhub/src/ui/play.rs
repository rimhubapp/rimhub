//! Before playing: the "Before you play" popup, the offer after the game emptied its list, the
//! "Running" mark in the status bar, and Settings' Play section (how the game starts, and with
//! which launch arguments). The behaviour is `before_play`'s; this only draws it.

use crate::language::tr;
use crate::tr_n;
use rune::{El, Icon, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, Kit, SegmentedControl, StateColors, TextInput,
};

use super::{act, lucide, settings};
use crate::app::{Action, App};
use crate::before_play::Way;

/// A quiet button: the fix at the end of an issue's row.
fn quiet(
    key: &'static str,
    label: String,
    action: Action,
    icon: Option<&'static Icon>,
    k: &Kit,
) -> El {
    let b = Button::new(label)
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::ExtraLarge)
        .on_press(move |s: &mut App| act(s, action.clone()));
    let b = match icon {
        Some(i) => b.icon(i),
        None => b,
    };
    b.build(k).key(key)
}

/// One issue: its severity icon, a short line, and its fix at the right. A fix that doesn't fit
/// beside the line drops under it.
fn issue(
    key: &str,
    first: bool,
    tone: StateColors,
    mark: &'static Icon,
    said: String,
    fixes: Vec<El>,
    k: &Kit,
) -> El {
    row()
        .key(key)
        .w_full()
        .gap(10.0)
        .py(10.0)
        .center_y()
        .flex_wrap()
        .border_sides(
            [if first { 0.0 } else { 1.0 }, 0.0, 0.0, 0.0],
            k.c.border_muted,
        )
        .child(icon(mark, 16.0).color(tone.icon))
        .child(
            text(said)
                .font(k.ty.ui)
                .color(k.c.text_base)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .children((!fixes.is_empty()).then(|| row().gap(4.0).center_y().children(fixes)))
}

/// The fix the footer's primary button carries: the first issue's own remedy, so the answer to
/// "what should I do" is the highlighted button, and "Play anyway" is the plain way out.
fn primary_fix(way: Way, hunt_free: bool, k: &Kit) -> El {
    let primary =
        |key: &'static str, label: String, action: Action, icon: Option<&'static Icon>| {
            let b = Button::new(label)
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::ExtraLarge)
                .on_press(move |s: &mut App| act(s, action.clone()));
            let b = match icon {
                Some(i) => b.icon(i),
                None => b,
            };
            b.build(k).key(key)
        };
    match way {
        Way::Errors if hunt_free => primary(
            "before-play-hunt",
            tr("Find the broken mod").into(),
            Action::HuntStart,
            Some(&lucide::SEARCH),
        ),
        Way::Errors => primary(
            "before-play-problems",
            tr("Show").into(),
            Action::PlayProblems,
            None,
        ),
        Way::Sort => primary("before-play-sort", tr("Sort").into(), Action::PlaySort, None).help(tr(
            "Shows the order the rules ask for, to keep or discard. Nothing is written before Save.",
        )),
        Way::Unsaved => primary(
            "before-play-save",
            tr("Save and play").into(),
            Action::PlaySave,
            None,
        ),
    }
}

pub fn overlay(s: &App, k: &Kit, layer: &mut Vec<El>) {
    if !s.play.open {
        return;
    }
    let way_in = s.in_the_way();
    let listed = way_in.rows();
    // One fix is promoted to the footer, its row keeping only what is left over: Sort when the
    // list needs it (cheap, and undoable before Save), otherwise the first issue's own.
    let lead = listed
        .iter()
        .map(|(way, _)| *way)
        .find(|way| *way == Way::Sort)
        .or_else(|| listed.first().map(|(way, _)| *way));
    let hunt_free = s.hunt.is_none();
    let rows = listed.into_iter().enumerate().map(|(at, (way, said))| {
        let first = at == 0;
        match way {
            Way::Errors => {
                let promoted = lead == Some(Way::Errors);
                let mut fixes = Vec::new();
                // The footer takes the hunt, or "Show" when no hunt can start; the row keeps the rest.
                if !promoted || hunt_free {
                    fixes.push(quiet(
                        "before-play-show",
                        tr("Show").into(),
                        Action::PlayProblems,
                        None,
                        k,
                    ));
                }
                if hunt_free && !promoted {
                    fixes.push(quiet(
                        "before-play-hunt",
                        tr("Find the broken mod").into(),
                        Action::HuntStart,
                        Some(&lucide::SEARCH),
                        k,
                    ));
                }
                issue("before-play-errors", first, k.c.danger, &lucide::CIRCLE_ALERT, said, fixes, k)
            }
            Way::Sort => {
                let fixes = if lead == Some(Way::Sort) {
                    Vec::new()
                } else {
                    vec![quiet(
                        "before-play-sort",
                        tr("Sort").into(),
                        Action::PlaySort,
                        None,
                        k,
                    )
                    .help(tr(
                        "Shows the order the rules ask for, to keep or discard. Nothing is written before Save.",
                    ))]
                };
                issue("before-play-sorting", first, k.c.info, &lucide::INFO, said, fixes, k)
            }
            Way::Unsaved => issue("before-play-unsaved", first, k.c.warning, &lucide::ALERT, said, Vec::new(), k),
        }
    });
    let plain = |key: &'static str, label: String, action: Action| {
        Button::new(label)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::ExtraLarge)
            .on_press(move |s: &mut App| act(s, action.clone()))
            .build(k)
            .key(key)
    };
    let cancel = plain("before-play-cancel", tr("Cancel").into(), Action::PlayClose);
    let anyway = plain(
        "before-play-anyway",
        if way_in.unsaved {
            tr("Play with the saved list").into()
        } else {
            tr("Play anyway").into()
        },
        Action::PlayForce,
    );
    // "Save and play" is a plain button when another issue leads, and the primary when it does.
    let save = (way_in.unsaved && lead != Some(Way::Unsaved)).then(|| {
        plain(
            "before-play-save",
            tr("Save and play").into(),
            Action::PlaySave,
        )
    });
    let primary = lead.map(|way| primary_fix(way, hunt_free, k));
    let body = col()
        .key("before-play")
        .w_full()
        .px(18.0)
        .pt(4.0)
        .pb(6.0)
        .children(rows);
    let footer = row()
        .key("before-play-ways")
        .w_full()
        .gap(8.0)
        .px(2.0)
        .py(12.0)
        .justify_end()
        .center_y()
        .child(cancel)
        .child(anyway)
        .children(save)
        .children(primary);
    // The dialog's own scrim is faint; a second one makes the list recede while a choice is
    // pending. It sits under the dialog's layer, so the dialog still takes the presses.
    layer.push(
        el().key("before-play-scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(k.c.scrim)
            .a11y_hidden(),
    );
    Dialog::new("before-play-dialog", tr("Before you play"))
        .width(440.0)
        .fit()
        .open(true)
        .on_close(|s: &mut App| act(s, Action::PlayClose))
        .child(body)
        .footer(footer)
        .build(k, layer);
}

// A strip under the top bar when the game has emptied its list of mods, as it does on its first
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
        .control_size(ControlSize::ExtraLarge)
        .on_press(|s: &mut App| act(s, Action::GameResetUseLast))
        .build(k)
        .key("reset-use-last");
    let use_file = Button::new(tr("Use the file's"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::ExtraLarge)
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

/// `ModsConfig.xml` changed outside RimHub: which load order to go on with. Save and Play are
/// refused until it's answered, so it's asked where it can't be missed. `reset_offer` asks
/// instead when the game emptied the list.
pub fn outside_offer(s: &App, k: &Kit) -> Option<El> {
    if s.live.outside.is_none() || s.live.reset.is_some() {
        return None;
    }
    let tone = k.c.warning.fg;
    let button = |key: &str, label: &str, variant, help: &str, action: Action| {
        Button::new(label.to_owned())
            .variant(variant)
            .control_size(ControlSize::ExtraLarge)
            .on_press(move |s: &mut App| act(s, action.clone()))
            .build(k)
            .key(key.to_owned())
            .help(help.to_owned())
    };
    // Neither leads: taking the file's order drops unsaved changes, keeping yours drops what the
    // other program wrote.
    let use_disk = button(
        "outside-use",
        tr("Use disk order"),
        ButtonVariant::Neutral,
        tr("Replace your current list with the one in ModsConfig.xml"),
        Action::UseOutsideOrder,
    );
    let keep = button(
        "outside-keep",
        tr("Keep my order"),
        ButtonVariant::Neutral,
        tr("The next save will overwrite ModsConfig.xml with this list."),
        Action::KeepMyOrder,
    );
    Some(
        row()
            .key("outside-offer")
            .role("alert")
            .label(crate::tr!(
                "Load order changed outside {}",
                crate::brand::NAME
            ))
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
                text(tr(
                    "The game or another program changed ModsConfig.xml. Choose a load order: Save and Play wait until you do.",
                ))
                .key("outside-offer-said")
                .font(k.ty.ui)
                .color(k.c.text_base)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
            )
            .child(row().gap(6.0).center_y().child(use_disk).child(keep)),
    )
}

/// After a game started from RimHub ends: one small banner asking whether the player can say
/// if its mods worked. Never while a game runs, never a dialog.
pub fn session_prompt(s: &App, k: &Kit) -> Option<El> {
    if !s.settings.prefs.ask_after_games {
        return None;
    }
    s.sessions.asking(s.live.running)?;
    let tone = k.c.info.fg;
    let button = |key: &str, label: &str, variant, action: Action| {
        Button::new(label.to_owned())
            .variant(variant)
            .control_size(ControlSize::ExtraLarge)
            .on_press(move |s: &mut App| act(s, action.clone()))
            .build(k)
            .key(key.to_owned())
    };
    Some(
        row()
            .key("session-prompt")
            .role("region")
            .label(tr("Question about your last game"))
            .w_full()
            .px(16.0)
            .py(8.0)
            .gap(16.0)
            .flex_wrap()
            .center_y()
            .fill(tone.alpha(0.10))
            .border_sides([0.0, 0.0, 1.0, 0.0], tone.alpha(0.45))
            .child(el().w(3.0).h(28.0).radius(2.0).fill(tone))
            .child(
                text(tr(
                    "Can you answer some questions about whether mods worked in your last game?",
                ))
                .key("session-prompt-said")
                .font(k.ty.ui)
                .color(k.c.text_base)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
            )
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(button(
                        "session-prompt-yes",
                        tr("Yes"),
                        ButtonVariant::Submit,
                        Action::SurveyOpen,
                    ))
                    .child(button(
                        "session-prompt-later",
                        tr("Not now"),
                        ButtonVariant::Neutral,
                        Action::SurveyDismiss { never: false },
                    ))
                    .child(button(
                        "session-prompt-never",
                        tr("Don't ask again"),
                        ButtonVariant::Neutral,
                        Action::SurveyDismiss { never: true },
                    )),
            ),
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

/// "Answer about mods", by Play while a game RimHub started runs and "Ask after games" is on: a
/// quiet button, never a banner or a dialog during the game.
pub fn answer_now(s: &App) -> Option<El> {
    crate::session::can_answer_now(s).then(|| {
        super::atlas::button(
            "play-answer",
            tr("Answer about mods"),
            super::atlas::Kind::Quiet,
            None,
        )
        .help(tr(
            "Say which mods of the running game worked. Answers are kept, and you can change them when the game ends. You can also mark mods at any time from their menu, the About tab, or the answers page.",
        ))
        .on_press(|s: &mut App| act(s, Action::SurveyNow))
    })
}

/// Settings' Play section: how Play starts the game, and what it gives it.
pub fn settings(s: &App, k: &Kit) -> El {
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
            SegmentedControl::new(&ways, Some(usize::from(crate::play::launches_directly(s))))
                .label(tr("Launch method"))
                .fit()
                .on_pick(|s: &mut App, i, _: &mut Tx| act(s, Action::LaunchDirectly { on: i == 1 }))
                .build(k)
                .key("settings-launch"),
            tr("Direct launch bypasses Steam."),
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
        .help(tr("Examples: -logfile, -popupwindow, -savedatafolder=…"));
    settings::section(tr("Play"), &lucide::PLAY, k)
        .child(settings::setting_row(
            tr("Launch method").into(),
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
                .child(words_unbroken(
                    tr("Examples: -logfile, -popupwindow, -savedatafolder=…"),
                    k,
                )),
        )
}

/// A hint whose words each stay whole: wrapping text may break after a flag's hyphen, which
/// leaves "-" at the end of one line and "savedatafolder=…" at the start of the next.
fn words_unbroken(says: &str, k: &Kit) -> El {
    row().w_full().flex_wrap().gap(4.0).children(
        says.split_whitespace()
            .map(|word| text(word.to_owned()).font(k.ty.small).color(k.c.text_faint)),
    )
}
