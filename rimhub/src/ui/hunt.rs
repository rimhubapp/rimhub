//! The inspector's Mod hunt view: which round it is and how far there is to go, the three steps
//! of a round (Save, play, say how it went), the suspects left, and at the end the mod found
//! with the two ways out. Plus the load order header's chip that brings the view back.

use crate::language::tr;
use crate::tr;
use rune::{El, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ScrollBar};

use super::{act, lucide};
use crate::app::{Action, App};
use crate::hunt::{Backup, Hunt};
use crate::workbench::{Inspector, View};

/// Suspects listed by name at most; the rest are counted.
const LISTED: usize = 40;

pub fn view(s: &App, k: &Kit) -> El {
    let Some(h) = &s.hunt else {
        return super::empty::state(
            "hunt-idle",
            &lucide::SEARCH,
            tr("No mod hunt under way"),
            Some(tr("Start one from the load order's ⋯ menu or Ctrl+K")),
            k,
        );
    };
    let body = if h.asking() {
        asking(s, h, k)
    } else {
        ended(s, h, k)
    };
    col().key("hunt").w_full().min_h(0.0).child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .padding(14.0)
            .gap(16.0)
            .scroll(ScrollSpec::default())
            .child(body)
            .scroll_bar(k),
    )
}

fn button(label: &str, key: &str, variant: ButtonVariant, action: Action, k: &Kit) -> El {
    Button::new(label.to_owned())
        .variant(variant)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut App| act(s, action.clone()))
        .build(k)
        .key(key.to_owned())
}

/// One segment per round, those answered filled: how far the hunt has come, at a glance.
fn progress(h: &Hunt, k: &Kit) -> El {
    let done = h.answered as usize;
    let total = done + h.rounds_left().max(1) as usize;
    (0..total).fold(
        row()
            .key("hunt-progress")
            .role("progressbar")
            .label(tr!("Round {} of about {}", h.round(), total))
            .w_full()
            .gap(3.0),
        |r, at| {
            let fill = match at {
                _ if at < done => k.c.text_accent,
                _ if at == done => k.c.text_accent.alpha(0.45),
                _ => k.c.layer_02,
            };
            r.child(el().grow(1.0).h(4.0).radius(2.0).fill(fill))
        },
    )
}

fn step(n: usize, title: &str, says: &str, actions: El, k: &Kit) -> El {
    row()
        .key(format!("hunt-step-{n}"))
        .w_full()
        .gap(10.0)
        .child(
            col()
                .size(20.0, 20.0)
                .radius(10.0)
                .center()
                .border(1.0, k.c.border_base)
                .child(
                    text(n.to_string())
                        .font(k.ty.text_xsmall_medium)
                        .color(k.c.text_muted),
                ),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(
                    text(title.to_owned())
                        .font(k.ty.ui_medium)
                        .color(k.c.text_strong),
                )
                .children((!says.is_empty()).then(|| {
                    text(says.to_owned())
                        .font(k.ty.small)
                        .color(k.c.text_muted)
                        .wrap()
                }))
                .child(row().w_full().child(actions)),
        )
}

fn asking(s: &App, h: &Hunt, k: &Kit) -> El {
    let suspects = h.suspects();
    let off = h.off();
    let left = h.rounds_left() as usize;
    let status = col()
        .key("hunt-status")
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&lucide::SEARCH, 14.0).color(k.c.text_accent))
                .child(
                    text(tr!("Round {}", h.round()))
                        .font(k.ty.body_medium)
                        .color(k.c.text_strong)
                        .key("hunt-round"),
                )
                .child(el().grow(1.0))
                .child(
                    text(crate::tr_n!(
                        left,
                        "about {} round left",
                        "about {} rounds left"
                    ))
                    .font(k.ty.small)
                    .color(k.c.text_muted),
                ),
        )
        .child(progress(h, k))
        .child(
            text(tr!(
                "{} left. This round switches {} off; the rest stay on.",
                crate::tr_n!(suspects.len(), "{} suspect", "{} suspects"),
                crate::tr_n!(off.len(), "{} mod", "{} mods")
            ))
            .font(k.ty.small)
            .color(k.c.text_muted)
            .wrap(),
        );
    let unsaved = s.mods.changes() > 0;
    let save = if s.game.is_none() {
        text(tr(
            "Made-up mods can't be saved: start with --installed to hunt in your game",
        ))
        .font(k.ty.small)
        .color(k.c.text_faint)
        .grow(1.0)
        .min_w(0.0)
        .wrap()
    } else if unsaved || s.is_saving() {
        Button::new(if s.is_saving() {
            tr("Saving…")
        } else {
            tr("Save")
        })
        .icon(&lucide::SAVE)
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Small)
        .disabled(s.is_saving())
        .on_press(|s: &mut App| act(s, Action::Save))
        .build(k)
        .key("hunt-save")
    } else {
        row()
            .key("hunt-saved")
            .gap(6.0)
            .center_y()
            .child(icon(&lucide::CHECK, 12.0).color(k.c.success.fg))
            .child(
                text(tr("Saved"))
                    .font(k.ty.small_medium)
                    .color(k.c.success.fg),
            )
    };
    let play = Button::new(tr("Play"))
        .icon(&lucide::PLAY)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .on_press(|s: &mut App| act(s, Action::Play))
        .build(k)
        .key("hunt-play");
    let answers = row()
        .key("hunt-answers")
        .gap(8.0)
        .flex_wrap()
        .child(button(
            tr("Still broken"),
            "hunt-broken",
            ButtonVariant::Neutral,
            Action::HuntAnswer { works: false },
            k,
        ))
        .child(button(
            tr("Works now"),
            "hunt-works",
            ButtonVariant::Neutral,
            Action::HuntAnswer { works: true },
            k,
        ));
    let steps = col()
        .key("hunt-steps")
        .w_full()
        .gap(14.0)
        .child(step(
            1,
            tr("Save this round"),
            tr("Writes this round's load order to ModsConfig.xml."),
            save,
            k,
        ))
        .child(step(
            2,
            tr("Play and look"),
            tr("Don't load or save a colony during a round: the main menu or a new test colony shows whether it breaks."),
            play,
            k,
        ))
        .child(step(3, tr("How did it go?"), "", answers, k));
    col()
        .w_full()
        .gap(18.0)
        .child(status)
        .children(backup(s, h, k))
        .child(steps)
        .child(el().key("hunt-stop-row").child(button(
            tr("Stop and put my list back"),
            "hunt-cancel",
            ButtonVariant::GhostMuted,
            Action::HuntCancel,
            k,
        )))
        .child(suspect_list(s, h, &suspects, k))
}

/// What became of the newest save, copied before the hunt began as RimStack copies it, and the
/// way to its copy.
fn backup(s: &App, h: &Hunt, k: &Kit) -> Option<El> {
    let (glyph, tone, said) = match &h.backup {
        Backup::None if s.game.is_none() => (
            &lucide::INFO,
            k.c.text_faint,
            tr("Made-up mods have no saves. With your game, the newest save is copied before a hunt begins.")
                .to_string(),
        ),
        Backup::None => return None,
        Backup::Copying => (
            &lucide::CLOCK,
            k.c.text_muted,
            tr("Copying your newest save first…").to_string(),
        ),
        Backup::Copied { save, .. } => (
            &lucide::CHECK,
            k.c.text_muted,
            tr!("Your newest save, {}, was copied before the hunt began.", save),
        ),
        Backup::Failed { why } => (
            &lucide::ALERT,
            k.c.warning.fg,
            tr!("Your newest save wasn't copied: {}", why),
        ),
    };
    let open = matches!(h.backup, Backup::Copied { .. }).then(|| {
        Button::new(tr("Open the copies"))
            .icon(&lucide::FOLDER)
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut App| act(s, Action::HuntOpenBackups))
            .build(k)
            .key("hunt-backups")
            .help(tr(
                "Open RimHub's save-before-search folder, where the copy is kept",
            ))
    });
    Some(
        row()
            .key("hunt-backup")
            .w_full()
            .gap(8.0)
            .flex_wrap()
            .center_y()
            .child(
                row()
                    .grow(1.0)
                    .min_w(180.0)
                    .gap(8.0)
                    .child(icon(glyph, 12.0).color(tone))
                    .child(
                        text(said)
                            .font(k.ty.small)
                            .color(tone)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    ),
            )
            .children(open),
    )
}

/// The suspects by name, a dot saying whether each is on this round; picking one selects it.
fn suspect_list(s: &App, h: &Hunt, suspects: &[u32], k: &Kit) -> El {
    let on = h.on();
    let rows = suspects
        .iter()
        .take(LISTED)
        .fold(col().gap(1.0), |c, &uid| {
            let name = s.mods.get(uid).map_or_else(String::new, |m| m.name.clone());
            let is_on = on.contains(&uid);
            c.child(
                row()
                    .key(format!("hunt-suspect-{uid}"))
                    .role("button")
                    .label(tr!(
                        "{}, {} this round",
                        name,
                        if is_on { "on" } else { "off" }
                    ))
                    .w_full()
                    .px(6.0)
                    .py(4.0)
                    .gap(8.0)
                    .radius(5.0)
                    .center_y()
                    .hover(k.c.hover)
                    .child(el().size(6.0, 6.0).radius(3.0).fill(if is_on {
                        k.c.text_accent
                    } else {
                        k.c.border_base
                    }))
                    .child(
                        text(name)
                            .font(k.ty.small)
                            .color(if is_on { k.c.text_base } else { k.c.text_faint })
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                        super::go(
                            s,
                            Action::Select {
                                name: format!("#{uid}"),
                            },
                            tx,
                        );
                    }),
            )
        });
    let more = suspects.len().saturating_sub(LISTED);
    col()
        .key("hunt-suspects")
        .w_full()
        .gap(6.0)
        .child(
            text(tr!("SUSPECTS · {}", suspects.len()))
                .font(k.ty.text_xsmall_medium)
                .color(k.c.text_muted),
        )
        .child(rows)
        .children((more > 0).then(|| {
            text(tr!("and {} more", more))
                .font(k.ty.small)
                .color(k.c.text_faint)
                .pl(20.0)
        }))
}

fn ended(s: &App, h: &Hunt, k: &Kit) -> El {
    let name = |uid: u32| s.mods.get(uid).map_or_else(String::new, |m| m.name.clone());
    let as_was = |variant| {
        button(
            tr("My list as it was"),
            "hunt-cancel",
            variant,
            Action::HuntCancel,
            k,
        )
    };
    let note = text(tr("Nothing reaches the game before Save."))
        .font(k.ty.small)
        .color(k.c.text_faint);
    let rounds = h.answered as usize;
    if let Some(found) = h.found() {
        let found_name = name(found);
        return col()
            .key("hunt-found")
            .w_full()
            .gap(12.0)
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(icon(&lucide::CHECK, 14.0).color(k.c.success.fg))
                    .child(
                        text(crate::tr_n!(
                            rounds,
                            "Found in {} round",
                            "Found in {} rounds"
                        ))
                        .font(k.ty.small_medium)
                        .color(k.c.success.fg),
                    ),
            )
            .child(
                text(found_name.clone())
                    .font(k.ty.body_medium)
                    .color(k.c.text_strong)
                    .wrap()
                    .key("hunt-found-name"),
            )
            .child(
                text(tr("is the mod that breaks the game."))
                    .font(k.ty.small)
                    .color(k.c.text_muted)
                    .wrap(),
            )
            .child(
                row()
                    .key("hunt-end")
                    .gap(8.0)
                    .flex_wrap()
                    .child(button(
                        tr("My list without it"),
                        "hunt-without",
                        ButtonVariant::Submit,
                        Action::HuntDropFound,
                        k,
                    ))
                    .child(as_was(ButtonVariant::Neutral)),
            )
            .child(note)
            .children(backup(s, h, k))
            .child(
                row().child(
                    Button::new(tr!("Show {}", found_name))
                        .variant(ButtonVariant::GhostMuted)
                        .control_size(ControlSize::Small)
                        .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                            super::go(
                                s,
                                Action::Select {
                                    name: format!("#{found}"),
                                },
                                tx,
                            );
                        })
                        .build(k)
                        .key("hunt-show-found"),
                ),
            );
    }
    // Stuck: the suspects left need each other.
    let suspects = h.suspects();
    col()
        .key("hunt-stuck")
        .w_full()
        .gap(12.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(icon(&lucide::INFO, 14.0).color(k.c.warning.fg))
                .child(
                    text(tr("One of these breaks the game"))
                        .font(k.ty.body_medium)
                        .color(k.c.text_strong),
                ),
        )
        .child(
            text(tr(
                "They need each other, so no round can switch one off without the rest.",
            ))
            .font(k.ty.small)
            .color(k.c.text_muted)
            .wrap(),
        )
        .child(suspect_list(s, h, &suspects, k))
        .child(as_was(ButtonVariant::Submit))
        .child(note)
}

/// The load order header's way back to the hunt while the inspector shows something else.
pub fn chip(s: &App, k: &Kit) -> Option<El> {
    let h = s.hunt.as_ref()?;
    if s.view() == View::Hunt {
        return None;
    }
    let label = match h.asking() {
        true => tr!("Hunt · round {}", h.round()),
        false => tr("Hunt · done").into(),
    };
    let fg = k.c.text_accent;
    Some(
        row()
            .key("active-hunt")
            .role("button")
            .label(tr!("{}: show the mod hunt", label))
            .focusable(true)
            .h(24.0)
            .px(7.0)
            .gap(4.0)
            .center_y()
            .radius(5.0)
            .fill(fg.alpha(0.12))
            .border(1.0, fg.alpha(0.35))
            .hover(fg.alpha(0.22))
            .child(icon(&lucide::SEARCH, 12.0).color(fg))
            .child(text(label).font(k.ty.small_medium).color(fg))
            .on_press(|s: &mut App| {
                act(
                    s,
                    Action::Inspect {
                        view: Inspector::Hunt,
                    },
                )
            })
            .help(tr("Show the mod hunt in the inspector")),
    )
}

/// The inspector header's count for the hunt.
pub fn header_count(s: &App) -> Option<String> {
    let h = s.hunt.as_ref()?;
    Some(match (h.asking(), h.found()) {
        (true, _) => tr!("round {}", h.round()),
        (false, Some(_)) => tr("found").into(),
        (false, None) => tr("can't narrow further").into(),
    })
}
