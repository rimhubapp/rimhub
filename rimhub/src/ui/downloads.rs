//! The Downloads panel: the paste box, what the paste was understood as, and the queue.

use crate::language::tr;
use crate::tr;
use std::borrow::Cow;

use rune::{El, GrowthSpec, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Kit, Progress, ScrollBar as _,
    TextArea,
};

use super::{act, surfaces};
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
        .child(updates_card(s, k))
        .children(changed_card(s, k))
        .child(split)
}

/// A date for a Workshop time, in the player's time zone.
fn day_of(secs: u64) -> String {
    i64::try_from(secs)
        .ok()
        .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
        .map_or_else(String::new, |date| {
            date.with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        })
}

/// Updates waiting upstream: what the last check found, Check for updates, and each mod's way
/// to update.
fn updates_card(s: &App, k: &Kit) -> El {
    use crate::mod_updates::remote::{self, Via};

    let r = &s.mod_updates.remote;
    let rows = remote::shown(s);
    let checking = r.checking();
    let status = if checking {
        tr("Checking for updates…").to_owned()
    } else {
        remote::checked_said(s)
    };
    let installed = rows
        .iter()
        .filter(|row| row.row.via != Via::Watched)
        .count();
    let head = row()
        .key("downloads-updates-head")
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(
            text(tr("MOD UPDATES"))
                .font(k.ty.text_xsmall_medium)
                .color(k.c.text_muted),
        )
        .children((!rows.is_empty()).then(|| {
            Badge::new(rows.len().to_string())
                .variant(BadgeVariant::Accent)
                .build(k)
                .key("downloads-updates-count")
        }))
        .child(
            text(status)
                .key("downloads-updates-status")
                .role("status")
                .font(k.ty.small)
                .color(if checking {
                    k.c.text_accent
                } else {
                    k.c.text_faint
                })
                .shrink()
                .truncate(),
        )
        .child(el().grow(1.0))
        .children((installed > 1).then(|| {
            Button::new(tr("Update all"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(checking)
                .on_press(|s: &mut App| act(s, Action::ModUpdateAll))
                .build(k)
                .key("downloads-updates-all")
                .help(tr("Queues every installed mod's update in Downloads"))
        }))
        .child(
            Button::new(tr("Check for updates"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(checking)
                .on_press(|s: &mut App| act(s, Action::ModUpdatesCheck))
                .build(k)
                .key("downloads-updates-check")
                .help(tr(
                    "Asks Steam about your Workshop mods and SteamCMD copies (only their ids are sent) and Git about each checkout in the Mods folder",
                )),
        );
    let mut list = col().key("downloads-updates-list").w_full().gap(2.0);
    for item in &rows {
        let name = item.name();
        let key = match item.uid {
            Some(uid) => format!("downloads-update-{uid}"),
            None => format!("downloads-update-w{}", item.row.id),
        };
        let said = match item.row.via {
            Via::Git => crate::tr_n!(
                usize::try_from(item.row.behind).unwrap_or(usize::MAX),
                "{} commit behind",
                "{} commits behind"
            ),
            Via::Watched => tr!("Updated on the Workshop {}", day_of(item.row.now)),
            _ => tr!(
                "Your copy is from {}; the Workshop's from {}",
                day_of(item.row.have),
                day_of(item.row.now)
            ),
        };
        let place = match (item.uid, item.active) {
            (None, _) => tr("Not installed"),
            (Some(_), true) => tr("Active"),
            (Some(_), false) => tr("Inactive"),
        };
        let go = {
            let name = name.clone();
            Button::new(tr(item.row.via.verb()))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| act(s, Action::ModUpdate { name: name.clone() }))
                .build(k)
                .key(format!("{key}-go"))
        };
        let notes = (item.row.via != Via::Git).then(|| {
            let id = item.row.id.clone();
            Button::new(tr("Change notes"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::WorkshopOpenPage {
                            id: Some(id.clone()),
                            change_notes: true,
                        },
                    )
                })
                .build(k)
                .key(format!("{key}-notes"))
        });
        list = list.child(
            row()
                .key(key.clone())
                .role("listitem")
                .label(tr!("{}: {}", item.row.name, said))
                .w_full()
                .h(30.0)
                .gap(8.0)
                .center_y()
                .child(
                    text(tr(item.row.via.label()))
                        .font(k.ty.text_xsmall_medium)
                        .color(match item.row.via {
                            Via::Git => k.c.warning.fg,
                            Via::Watched => k.c.text_accent,
                            _ => k.c.text_muted,
                        })
                        .w(72.0)
                        .truncate(),
                )
                .child(
                    text(item.row.name.clone())
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .shrink()
                        .truncate(),
                )
                .child(
                    text(said)
                        .key(format!("{key}-said"))
                        .font(k.ty.small)
                        .color(k.c.text_muted)
                        .shrink()
                        .truncate(),
                )
                .child(el().grow(1.0))
                .child(text(place).font(k.ty.small).color(k.c.text_faint))
                .children(notes)
                .child(go),
        );
    }
    for (n, item) in r.report.unchecked.iter().enumerate() {
        list = list.child(
            row()
                .key(format!("downloads-unchecked-{n}"))
                .role("listitem")
                .label(tr!("{}: not checked. {}", item.name, item.problem))
                .w_full()
                .h(26.0)
                .gap(8.0)
                .center_y()
                .child(
                    text(tr("Git"))
                        .font(k.ty.text_xsmall_medium)
                        .color(k.c.danger.fg)
                        .w(72.0),
                )
                .child(
                    text(item.name.clone())
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .shrink()
                        .truncate(),
                )
                .child(
                    text(tr!("Not checked: {}", item.problem))
                        .font(k.ty.small)
                        .color(k.c.danger.fg)
                        .shrink()
                        .truncate(),
                ),
        );
    }
    let note = match (&r.report.problem, r.report.checked, rows.is_empty()) {
        (Some(why), _, _) => Some((
            tr!("Steam couldn't be asked about updates: {}", why),
            k.c.warning.fg,
        )),
        (None, None, _) if !checking && !s.settings.prefs.mod_checks => Some((
            tr("Nothing is asked until you check. Checks by themselves can be turned on in Settings.")
                .to_owned(),
            k.c.text_faint,
        )),
        (None, Some(_), true) if !checking && r.report.unchecked.is_empty() => Some((
            tr("Every mod checked is up to date").to_owned(),
            k.c.text_faint,
        )),
        _ => None,
    };
    let listed = !rows.is_empty() || !r.report.unchecked.is_empty();
    col()
        .key("downloads-updates")
        .role("region")
        .label(tr("Mod updates"))
        .w_full()
        .max_w(1280.0)
        .px(14.0)
        .py(10.0)
        .gap(6.0)
        .fill(surfaces().panel)
        .border_sides([0.0, 1.0, 1.0, 1.0], k.c.border_weak)
        .child(head)
        .children(note.map(|(said, tone)| {
            text(said)
                .key("downloads-updates-note")
                .font(k.ty.small)
                .color(tone)
                .wrap()
        }))
        .children(listed.then(|| list.max_h(170.0).min_h(0.0).scroll(ScrollSpec::default())))
}

/// Settings' Mod updates section: checks by themselves, how often, and the last check.
pub fn update_settings(s: &App, k: &Kit) -> El {
    use crate::mod_updates::remote::{self, EVERY};
    use rune_kit::{SegmentedControl, Switch};

    let prefs = &s.settings.prefs;
    let every = SegmentedControl::new(
        &EVERY.map(|m| tr!("{} min", m)),
        EVERY.iter().position(|&m| m == prefs.mod_check_minutes),
    )
    .label(tr("How often"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| act(s, Action::ModUpdatesEvery { minutes: EVERY[i] }))
    .build(k)
    .key("settings-mod-updates-every");
    let last = if s.mod_updates.remote.checking() {
        tr("Checking for updates…").to_owned()
    } else {
        let r = &s.mod_updates.remote.report;
        match (r.checked, r.available.len()) {
            (None, _) => remote::checked_said(s),
            (Some(_), 0) => tr!(
                "{}; every mod checked is up to date",
                remote::checked_said(s)
            ),
            (Some(_), n) => format!(
                "{}; {}",
                remote::checked_said(s),
                crate::tr_n!(n, "{} mod has an update", "{} mods have an update")
            ),
        }
    };
    super::settings::section(tr("Mod updates"), &super::lucide::CLOCK, k)
        .key("settings-mod-updates")
        .child(super::settings::setting_row(
            tr("Check for mod updates by themselves").into(),
            tr("Asks Steam about your Workshop mods and SteamCMD copies (only their Workshop ids are sent) and Git about each checkout in the Mods folder. RimHub uses the network for this only while it's on, or when you press Check for updates."),
            Switch::new(prefs.mod_checks)
                .label(tr("Check for mod updates by themselves"))
                .hide_label()
                .on_toggle(|s: &mut App| {
                    let on = !s.settings.prefs.mod_checks;
                    act(s, Action::ModUpdatesAuto { on })
                })
                .build(k)
                .key("settings-mod-updates-auto"),
            k,
        ))
        .child(
            text(tr("How often"))
                .font(k.ty.small_medium)
                .color(k.c.text_muted)
                .mt(4.0),
        )
        .child(every)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(last)
                        .key("settings-mod-updates-last")
                        .role("status")
                        .font(k.ty.small)
                        .color(k.c.text_faint)
                        .shrink()
                        .wrap(),
                )
                .child(el().grow(1.0))
                .child(
                    Button::new(tr("Check for updates"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .disabled(s.mod_updates.remote.checking())
                        .on_press(|s: &mut App| act(s, Action::ModUpdatesCheck))
                        .build(k)
                        .key("settings-mod-updates-check"),
                ),
        )
        .child(super::settings::hint(
            tr("Updating is always your choice: each update waits in Downloads until you press it.")
                .into(),
            k,
        ))
}

fn changed_card(s: &App, k: &Kit) -> Option<El> {
    use crate::mod_updates::{self, Only, PAGE_SIZE};
    use crate::tr_n;

    let count = mod_updates::count(s);
    if count == 0 {
        return None;
    }
    let filters = [
        (Only::All, tr("All"), "all"),
        (Only::Active, tr("Active"), "active"),
        (Only::Inactive, tr("Inactive"), "inactive"),
    ];
    let filter = row()
        .key("downloads-changed-filter")
        .role("group")
        .label(tr("Changed mods shown"))
        .gap(4.0)
        .children(filters.map(|(only, label, key)| {
            Button::new(label)
                .control_size(ControlSize::Small)
                .variant(if only == s.mod_updates.only {
                    ButtonVariant::Neutral
                } else {
                    ButtonVariant::Ghost
                })
                .on_press(move |s: &mut App| act(s, Action::ChangedFilter { only }))
                .build(k)
                .key(format!("downloads-changed-filter-{key}"))
        }));
    let fetch = Button::new(tr("Fetch change notes"))
        .control_size(ControlSize::Small)
        .disabled(s.mod_updates.progress.is_some())
        .on_press(|s: &mut App| act(s, Action::ChangedFetchNotes))
        .build(k)
        .key("downloads-changed-fetch")
        .help(tr(
            "Reads each mod's change notes from its Workshop page. Only the Workshop ids are sent.",
        ));
    let rows = mod_updates::rows(s);
    let pages = rows.len().div_ceil(PAGE_SIZE);
    let page = s.mod_updates.page.min(pages.saturating_sub(1));
    let mut contents = col().w_full().gap(4.0);
    let mut day = None;
    for item in rows.iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
        if day != Some(item.day.as_str()) {
            day = Some(&item.day);
            contents = contents.child(
                text(&item.day)
                    .font(k.ty.small_medium)
                    .color(k.c.text_muted),
            );
        }
        let uid = item.uid;
        let changed = item.changed;
        let body = col()
            .key(format!("downloads-changed-row-{uid}"))
            .gap(3.0)
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(
                        text(&changed.name)
                            .font(k.ty.ui_medium)
                            .grow(1.0)
                            .truncate(),
                    )
                    .child(
                        text(if item.active {
                            tr("Active")
                        } else {
                            tr("Inactive")
                        })
                        .font(k.ty.small)
                        .color(k.c.text_muted),
                    )
                    .child(
                        Button::new(tr("Show"))
                            .control_size(ControlSize::Small)
                            .on_press(move |s: &mut App| act(s, Action::ChangedShow { uid }))
                            .build(k)
                            .key(format!("downloads-changed-show-{uid}")),
                    )
                    .children((!changed.git).then(|| {
                        Button::new(tr("Change notes"))
                            .control_size(ControlSize::Small)
                            .on_press(move |s: &mut App| act(s, Action::ChangedOpenNotes { uid }))
                            .build(k)
                            .key(format!("downloads-changed-notes-{uid}"))
                    })),
            )
            .children(item.notes.iter().map(|note| {
                text(crate::logs::cut(&note.text, 240).into_owned())
                    .font(k.ty.small)
                    .wrap()
            }));
        contents = contents.child(body);
    }
    if rows.is_empty() {
        contents = contents.child(text(tr("No mods match")).font(k.ty.small));
    }
    Some(
        col()
            .key("downloads-changed")
            .role("region")
            .label(tr("Changed since the game last started"))
            .w_full()
            .max_w(1280.0)
            .max_h(220.0)
            .padding(14.0)
            .gap(6.0)
            .fill(surfaces().panel)
            .border_sides([0.0, 1.0, 1.0, 1.0], k.c.border_weak)
            .child(
                row()
                    .center_y()
                    .gap(8.0)
                    .flex_wrap()
                    .child(
                        text(tr_n!(
                            count,
                            "{} mod changed since the game was last started",
                            "{} mods changed since the game was last started"
                        ))
                        .font(k.ty.ui_medium)
                        .grow(1.0),
                    )
                    .child(filter)
                    .children(mod_updates::workshop_available(s).then_some(fetch)),
            )
            .children(s.mod_updates.progress.map(|(done, total)| {
                text(tr!("Asking Steam, {} of {}", (done + 1).min(total), total)).font(k.ty.small)
            }))
            .children(s.mod_updates.refused.then(|| {
                text(tr("Steam limited change note requests."))
                    .font(k.ty.small)
                    .color(k.c.warning.fg)
            }))
            .child(
                contents
                    .key(format!("downloads-changed-page-{page}"))
                    .min_h(0.0)
                    .scroll(ScrollSpec::default()),
            )
            .children((pages > 1).then(|| {
                row()
                    .gap(6.0)
                    .center_y()
                    .child(
                        Button::new(tr("Previous page"))
                            .control_size(ControlSize::Small)
                            .disabled(page == 0)
                            .on_press(move |s: &mut App| {
                                act(
                                    s,
                                    Action::ChangedPage {
                                        page: page.saturating_sub(1),
                                    },
                                )
                            })
                            .build(k)
                            .key("downloads-changed-previous"),
                    )
                    .child(text(tr!("{} of {}", page + 1, pages)).font(k.ty.small))
                    .child(
                        Button::new(tr("Next page"))
                            .control_size(ControlSize::Small)
                            .disabled(page + 1 == pages)
                            .on_press(move |s: &mut App| {
                                act(s, Action::ChangedPage { page: page + 1 })
                            })
                            .build(k)
                            .key("downloads-changed-next"),
                    )
            })),
    )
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
        (Some(t), Some(n)) => format!("{t} · {}", crate::tr_n!(n, "{} mod", "{} mods")),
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
        (0, 0, _) => (
            tr("Download"),
            tr("Nothing new to download yet").to_string(),
        ),
        (0, n, true) => (tr("Download"), tr!("{} waiting", n)),
        (0, n, false) => (tr("Resume"), tr!("{} waiting from last time", n)),
        (n, _, _) => (
            tr("Download"),
            crate::tr_n!(n, "{} new link to download", "{} new links to download"),
        ),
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
                    Some(p) => tr!("Downloading {}%", format!("{:.0}", p * 100.0)),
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
        (true, _) => (tr("Remove"), tr("Take it off the list")),
        (false, Kind::Unsubscribe) => (tr("Cancel"), tr("Keep this subscription")),
        (false, _) => (tr("Cancel"), tr("Stop this download")),
    };
    let cancel = Button::new(cancel_label)
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        // Steam can't be stopped once asked.
        .disabled(e.kind == Kind::Unsubscribe && e.state.running())
        .on_press(move |s: &mut App| act(s, Action::DownloadsCancel { id }))
        .build(k)
        .key(format!("download-{id}-cancel"))
        .help(cancel_help);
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
