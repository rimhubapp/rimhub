use crate::language::tr;
use crate::tr;
use rune::{El, ScrollSpec, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Switch};

use super::act;
use crate::app::{Action, App};
use crate::layout::Screen;
use crate::update_actions::Phase;

fn button(key: &str, label: &str, enabled: bool, action: Action, k: &Kit) -> El {
    Button::new(label)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .disabled(!enabled)
        .on_press(move |s: &mut App| act(s, action.clone()))
        .build(k)
        .key(key.to_owned())
}

/// A tinted strip under the top bar while an update is on offer or installing, with the
/// install one press away (as KeyKeeper does). It stays until Later or the installer starts.
pub fn notice(s: &App, k: &Kit) -> Option<El> {
    // Settings has the full update card, notes included.
    if s.screen == Screen::Settings {
        return None;
    }
    let updates = &s.updates;
    let busy = matches!(
        updates.phase,
        Phase::Downloading | Phase::Launching | Phase::Started
    );
    let release = if busy {
        updates.available.as_ref()?
    } else {
        updates.notice()?
    };
    let name = crate::brand::NAME;
    let failed = !busy && !updates.status.is_empty();
    let (title, detail) = match updates.phase {
        Phase::Downloading => (
            tr!("Downloading {} {}…", name, release.version.clone()),
            tr!(
                "The installer is checked against {}'s signature before it runs.",
                name
            ),
        ),
        Phase::Launching | Phase::Started => (
            tr!("Installing {} {}…", name, release.version.clone()),
            tr!("{} closes while the installer runs.", name),
        ),
        _ if failed => (
            tr("The update didn't install").to_string(),
            updates.status.clone(),
        ),
        _ => (
            tr!("{} {} is available", name, release.version.clone()),
            tr!("You have {}.", crate::update::current_version()),
        ),
    };
    let tone = if failed { k.c.danger.fg } else { k.c.info.fg };
    let words = col()
        .gap(1.0)
        .grow(1.0)
        .min_w(0.0)
        .child(
            text(title)
                .key("update-title")
                .font(k.ty.ui_medium)
                .color(k.c.text_strong),
        )
        .child(
            text(detail)
                .key("update-detail")
                .font(k.ty.small)
                .color(k.c.text_muted)
                .wrap(),
        );
    let actions = (!busy).then(|| {
        row()
            .gap(6.0)
            .center_y()
            .child(button(
                "update-dismiss",
                tr("Later"),
                true,
                Action::UpdateDismiss,
                k,
            ))
            .child(button(
                "update-details",
                tr("What's new"),
                true,
                Action::SettingsOpen,
                k,
            ))
            .child(
                Button::new(if failed {
                    tr("Try again")
                } else {
                    tr("Update")
                })
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Large)
                .on_press(|s: &mut App| act(s, Action::UpdateInstall))
                .build(k)
                .key("update-install"),
            )
    });
    Some(
        row()
            .key("update-notice")
            .role("region")
            .label(tr("Update available"))
            .w_full()
            .px(16.0)
            .py(8.0)
            .gap(16.0)
            .flex_wrap()
            .center_y()
            .fill(tone.alpha(0.12))
            .border_sides([0.0, 0.0, 1.0, 0.0], tone.alpha(0.45))
            .child(rune::el().w(3.0).h(28.0).radius(2.0).fill(tone))
            .child(words)
            .children(actions),
    )
}

/// Which releases the check looks for, and how often.
///
/// Both are dimmed while automatic checks are off, since nothing asks then.
fn cadence(s: &App, k: &Kit, on: bool) -> El {
    use crate::prefs::UPDATE_HOURS;
    use rune_kit::State;
    let prefs = &s.settings.prefs;
    let off = |c: rune_kit::SegmentedControl, n: usize| {
        (0..n).fold(c, |c, i| {
            c.segment_state(i, if on { State::Rest } else { State::Disabled })
        })
    };
    let channel = off(
        rune_kit::SegmentedControl::new(
            &[tr("Stable").to_owned(), tr("Beta").to_owned()],
            Some(usize::from(prefs.update_beta)),
        ),
        2,
    )
    .label(tr("Versions to look for"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut rune::Tx| act(s, Action::UpdateChannel { beta: i == 1 }))
    .build(k)
    .key("settings-update-channel");
    let every = off(
        rune_kit::SegmentedControl::new(
            &[
                tr("Hour").to_owned(),
                tr("6 hours").to_owned(),
                tr("Day").to_owned(),
                tr("Week").to_owned(),
            ],
            UPDATE_HOURS.iter().position(|&h| h == prefs.update_hours),
        ),
        4,
    )
    .label(tr("Check for RimHub updates every"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut rune::Tx| {
        act(
            s,
            Action::UpdateEvery {
                hours: UPDATE_HOURS[i],
            },
        )
    })
    .build(k)
    .key("settings-update-every");
    let named = |label: &str, control: El| {
        col()
            .gap(4.0)
            .child(
                text(tr(label).to_owned())
                    .font(k.ty.small)
                    .color(k.c.text_muted),
            )
            .child(control)
    };
    row()
        .gap(20.0)
        .flex_wrap()
        .child(named("Versions to look for", channel))
        .child(named("Check for RimHub updates every", every))
}

pub fn settings(s: &App, k: &Kit) -> El {
    let updates = &s.updates;
    let supported = updates.supported();
    let idle = updates.phase == Phase::Idle;
    let status = match updates.phase {
        Phase::Idle if !updates.status.is_empty() => tr(updates.status.as_str()),
        Phase::Idle if !supported => tr("Updates are unavailable in this session"),
        Phase::Idle => "",
        Phase::Checking => tr("Checking for updates…"),
        Phase::Downloading => tr("Downloading and verifying the installer…"),
        Phase::Launching | Phase::Started => tr("Starting the installer…"),
    };
    let sf = super::surfaces();
    let mut section = super::settings::section(tr("RimHub updates"), &super::lucide::DOWNLOAD, k)
        .key("settings-updates");
    if updates.available.is_some() {
        section = section
            .padding(12.0)
            .radius(8.0)
            .fill(sf.panel)
            .border(1.0, k.c.bg_accent.alpha(0.55));
    } else {
        section = section.mt(6.0);
    }
    section = section.child(
        row()
            .gap(12.0)
            .center_y()
            .flex_wrap()
            .child(
                Switch::new(s.settings.prefs.check_updates)
                    .label(tr("Check for updates automatically"))
                    .disabled(!supported)
                    .on_toggle(|s: &mut App| {
                        act(
                            s,
                            Action::UpdateAuto {
                                on: !s.settings.prefs.check_updates,
                            },
                        );
                    })
                    .build(k)
                    .key("settings-update-auto"),
            )
            .child(button(
                "settings-update-check",
                tr("Check now"),
                supported && idle,
                Action::UpdateCheck,
                k,
            )),
    );
    section = section.child(cadence(s, k, s.settings.prefs.check_updates && supported));
    if !status.is_empty() {
        section = section.child(
            text(status.to_owned())
                .key("settings-update-status")
                .role("status")
                .font(k.ty.small)
                .color(k.c.text_muted)
                .wrap(),
        );
    }
    if let Some(release) = &updates.available {
        let notes = if release.notes.trim().is_empty() {
            tr("No release notes were published.").into()
        } else {
            release.notes.clone()
        };
        section = section
            .child(
                text(format!("{} · {}", tr("Update available"), release.version))
                    .font(k.ty.small_medium)
                    .color(k.c.text_strong)
                    .wrap(),
            )
            .child(
                col()
                    .key("settings-update-notes")
                    .w_full()
                    .max_h(116.0)
                    .padding(10.0)
                    .radius(6.0)
                    .fill(sf.well)
                    .scroll(ScrollSpec::default())
                    .child(
                        text(notes)
                            .font(k.ty.small)
                            .color(k.c.text_base)
                            .wrap()
                            .selectable(true),
                    ),
            )
            .child(
                row().child(
                    Button::new(tr("Update"))
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Large)
                        .disabled(!idle)
                        .on_press(|s: &mut App| act(s, Action::UpdateInstall))
                        .build(k)
                        .key("settings-update-install"),
                ),
            );
    }
    section
}
