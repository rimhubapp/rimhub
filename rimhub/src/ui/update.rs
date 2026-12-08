use rune::{El, ScrollSpec, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Switch};

use super::act;
use crate::app::{Action, App};
use crate::layout::Screen;
use crate::update_actions::Phase;

fn button(key: &str, label: &str, enabled: bool, action: Action, k: &Kit) -> El {
    Button::new(label)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .disabled(!enabled)
        .on_press(move |s: &mut App| act(s, action.clone()))
        .build(k)
        .key(key.to_owned())
}

pub fn notice(s: &App, k: &Kit) -> Option<El> {
    if s.screen == Screen::Settings {
        return None;
    }
    let release = s.updates.notice()?;
    Some(
        row()
            .key("update-notice")
            .role("region")
            .label("Update available")
            .w_full()
            .px(12.0)
            .py(4.0)
            .gap(8.0)
            .flex_wrap()
            .center_y()
            .fill(super::surfaces().panel)
            .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
            .child(
                text(format!("Update available · {}", release.version))
                    .font(k.ty.small_medium)
                    .color(k.c.text_strong),
            )
            .child(button(
                "update-details",
                "View update",
                true,
                Action::SettingsOpen,
                k,
            ))
            .child(button(
                "update-dismiss",
                "Later",
                true,
                Action::UpdateDismiss,
                k,
            )),
    )
}

pub fn settings(s: &App, k: &Kit) -> El {
    let updates = &s.updates;
    let supported = updates.supported();
    let idle = updates.phase == Phase::Idle;
    let status = match updates.phase {
        Phase::Idle if !updates.status.is_empty() => updates.status.as_str(),
        Phase::Idle if !supported => "Updates are unavailable in this session",
        Phase::Idle => "",
        Phase::Checking => "Checking for updates…",
        Phase::Downloading => "Downloading and verifying the installer…",
        Phase::Launching | Phase::Started => "Starting the installer…",
    };
    let sf = super::surfaces();
    let mut section = col().key("settings-updates").w_full().gap(8.0);
    if updates.available.is_some() {
        section = section
            .padding(12.0)
            .radius(8.0)
            .fill(sf.panel)
            .border(1.0, k.c.bg_accent.alpha(0.55));
    } else {
        section = section.mt(6.0);
    }
    section = section
        .child(
            text("Updates")
                .font(k.ty.small_medium)
                .color(k.c.text_muted),
        )
        .child(
            row()
                .gap(12.0)
                .center_y()
                .flex_wrap()
                .child(
                    Switch::new(s.settings.prefs.check_updates)
                        .label("Check for updates automatically")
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
                    "Check now",
                    supported && idle,
                    Action::UpdateCheck,
                    k,
                )),
        );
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
            "No release notes were published.".into()
        } else {
            release.notes.clone()
        };
        section = section
            .child(
                text(format!("Update available · {}", release.version))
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
                    Button::new("Update")
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Small)
                        .disabled(!idle)
                        .on_press(|s: &mut App| act(s, Action::UpdateInstall))
                        .build(k)
                        .key("settings-update-install"),
                ),
            );
    }
    section
}
