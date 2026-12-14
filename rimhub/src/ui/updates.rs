//! Mod updates on the Downloads screen: what the last check found, grouped by how each is
//! updated, and the copies and checkouts the check has something else to say about.
//!
//! Nothing here updates by itself: every Update and Update all is a press. Each group is an open
//! list under a small label, with a hairline between groups; rows are one line of name, a muted
//! old → new, a chip when there's something to say, and a quiet button at the end. Inactive mods
//! fold away under their active ones.

use std::collections::HashMap;

use rune::{Color, El, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use super::atlas;
use super::{act, lucide};
use crate::app::{Action, App};
use crate::language::tr;
use crate::mod_updates::remote::{self, Available, Group, Listed, Shown, Via};
use crate::tr;
use rimstack_core::mods::library::ModId;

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

/// What a chip says its tone is.
#[derive(Clone, Copy)]
enum Tone {
    Good,
    Bad,
    Warn,
}

/// A small status label that isn't a control: "Sent to Steam", "Not updated". Its words and
/// its icon say what it is, never colour alone.
fn chip(k: &Kit, key: String, said: String, tone: Tone, glyph: &'static rune::Icon) -> El {
    let (fg, bg): (Color, Color) = match tone {
        Tone::Good => (k.c.success.fg, k.c.success.bg),
        Tone::Bad => (k.c.danger.fg, k.c.danger.bg),
        Tone::Warn => (k.c.warning.fg, k.c.warning.bg),
    };
    row()
        .key(key)
        .role("status")
        .label(said.clone())
        .h(20.0)
        .px(6.0)
        .gap(4.0)
        .center_y()
        .radius(5.0)
        .fill(bg)
        .child(icon(glyph, 11.0).color(fg))
        .child(text(said).font(k.ty.text_xsmall_medium).color(fg))
}

fn quiet(said: &str) -> Button {
    Button::new(said.to_owned())
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
}

/// One line of a list.
struct Line {
    key: String,
    name: String,
    /// The muted text after the name: old → new, or how far behind.
    change: String,
    chips: Vec<El>,
    /// The quiet button at the end: its words, and what it does.
    go: Option<(String, Action, bool)>,
}

/// A list row: at least 56 points, the name first, what changed muted after it, then chips and
/// the row's one button at the end.
fn line(k: &Kit, l: Line) -> El {
    let key = l.key;
    let said = format!("{} {}", l.name, l.change);
    let mut r = row()
        .key(key.clone())
        .role("listitem")
        .label(said.trim().to_owned())
        .w_full()
        .min_h(56.0)
        .py(6.0)
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(
            text(l.name.clone())
                .font(k.ty.ui_medium)
                .color(k.c.text_base)
                .shrink()
                .truncate()
                .min_w(0.0)
                .help(l.name.clone()),
        )
        .child(
            text(l.change)
                .key(format!("{key}-change"))
                .font(k.ty.text_small)
                .color(k.c.text_muted)
                .shrink()
                .truncate(),
        )
        .children(l.chips)
        .child(el().grow(1.0));
    if let Some((words, action, enabled)) = l.go {
        let label = tr!("{}: {}", words, l.name);
        r = r.child(
            quiet(&words)
                .disabled(!enabled)
                .on_press(move |s: &mut App| act(s, action.clone()))
                .build(k)
                .key(format!("{key}-go"))
                .label(label),
        );
    }
    r
}

/// A group's label: its title in small capitals with how many are under it, and optionally one
/// button at its end.
fn heading(k: &Kit, key: &str, title: &str, count: usize, end: Option<El>) -> El {
    row()
        .key(key.to_owned())
        .role("heading")
        .label(title.to_owned())
        .w_full()
        .gap(8.0)
        .center_y()
        .child(atlas::label(title.to_owned()))
        .child(
            text(count.to_string())
                .font(k.ty.text_xsmall)
                .color(k.c.text_faint),
        )
        .child(el().grow(1.0))
        .children(end)
}

/// A group: its label, an optional note, then what's in it, with a hairline after it. Only the
/// group that needs the player's attention takes a tone; the rest are plain.
fn card(
    k: &Kit,
    key: &str,
    title: &str,
    count: usize,
    end: Option<El>,
    tone: Option<Color>,
    body: Vec<El>,
) -> El {
    let rule = tone.map_or(k.c.border_weak, |c| c.alpha(0.6));
    col()
        .key(key.to_owned())
        .role("region")
        .label(title.to_owned())
        .w_full()
        .gap(6.0)
        .pb(14.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], rule)
        .child(heading(k, &format!("{key}-heading"), title, count, end))
        .children(body)
}

fn note(k: &Kit, key: String, said: String) -> El {
    text(said)
        .key(key)
        .font(k.ty.text_small)
        .color(k.c.text_faint)
        .wrap()
}

/// What an update row says: its old → new for a Workshop copy, how far behind for a checkout.
fn change_of(row: &Available) -> String {
    match row.via {
        Via::Git => crate::tr_n!(
            usize::try_from(row.behind).unwrap_or(usize::MAX),
            "{} commit behind",
            "{} commits behind"
        ),
        Via::Watched => tr!("Updated {}", day_of(row.now)),
        _ => format!("{} → {}", day_of(row.have), day_of(row.now)),
    }
}

fn update_line(s: &App, k: &Kit, item: &Shown) -> El {
    let row = item.row;
    let key = match item.uid {
        Some(uid) => format!("downloads-update-{uid}"),
        None => format!("downloads-update-w{}", row.id),
    };
    let mut chips = Vec::new();
    if row.via == Via::Steam && s.mod_updates.remote.asked.contains(&row.id) {
        chips.push(chip(
            k,
            format!("{key}-sent"),
            tr("Sent to Steam").into(),
            Tone::Good,
            &lucide::CHECK,
        ));
    }
    if let Some(why) = remote::refused(s, &row.id) {
        chips.push(
            chip(
                k,
                format!("{key}-refused"),
                tr("Not updated").into(),
                Tone::Bad,
                &lucide::CIRCLE_ALERT,
            )
            .help(why),
        );
    }
    let busy = s.downloads.is_queued(&row.id);
    let words = match (row.via, busy) {
        (_, true) => tr("Updating…"),
        (Via::Watched, _) => tr("Download"),
        _ => tr("Update"),
    };
    let news = item
        .uid
        .filter(|_| matches!(row.via, Via::Steam | Via::SteamCmd | Via::Linked))
        .map(|uid| {
            quiet(tr("News"))
                .on_press(move |s: &mut App| {
                    super::hub::show(
                        s,
                        crate::hub::view::Scope::Mod {
                            name: format!("#{uid}"),
                        },
                        crate::hub::view::Since::All,
                    );
                })
                .build(k)
                .key(format!("{key}-news"))
        });
    line(
        k,
        Line {
            key,
            name: row.name.clone(),
            change: change_of(row),
            chips,
            go: Some((words.into(), Action::ModUpdate { name: item.name() }, !busy)),
        },
    )
    .children(news)
}

/// The foldable "Inactive mods" row under a list's active ones.
fn fold_row(k: &Kit, key: String, said: String, section: &str, open: bool) -> El {
    let section = section.to_owned();
    row()
        .key(key)
        .role("button")
        .label(said.clone())
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .w_full()
        .min_h(36.0)
        .gap(6.0)
        .center_y()
        .radius(6.0)
        .hover(k.c.hover)
        .child(
            icon(
                if open {
                    &lucide::CHEVRON_DOWN
                } else {
                    &lucide::CHEVRON_RIGHT
                },
                12.0,
            )
            .color(k.c.text_faint),
        )
        .child(text(said).font(k.ty.text_small).color(k.c.text_muted))
        .on_press(move |s: &mut App| {
            act(
                s,
                Action::ModUpdatesFold {
                    section: section.clone(),
                },
            )
        })
}

/// "Update in Steam" or "Update with SteamCMD": the active mods, then the inactive ones folded.
fn group(s: &App, k: &Kit, which: Group, rows: &[&Shown]) -> Option<El> {
    if rows.is_empty() {
        return None;
    }
    let (id, title, help) = match which {
        Group::Steam => (
            "steam",
            tr("Update in Steam"),
            tr("Start Steam and retry Update."),
        ),
        Group::SteamCmd => (
            "steamcmd",
            tr("Update with SteamCMD"),
            tr(
                "For the mods SteamCMD put in the game's Mods folder: each is downloaded again and replaces its folder.",
            ),
        ),
        Group::Git => (
            "git",
            tr("Update from Git"),
            tr(
                "Each checkout is pulled forward only: one with changes of its own is left alone and listed under Needs you.",
            ),
        ),
    };
    let all = quiet(tr("Update all"))
        .on_press(move |s: &mut App| act(s, Action::ModUpdateGroup { group: which }))
        .build(k)
        .key(format!("downloads-updates-{id}-all"))
        .label(tr!("Update all: {}", title))
        .help(help);
    // Checkouts are few and the player's own: all of them are listed.
    let (active, inactive): (Vec<&&Shown>, Vec<&&Shown>) = match which {
        Group::Git => (rows.iter().collect(), Vec::new()),
        _ => rows.iter().partition(|r| r.active),
    };
    let section = format!("{id}-inactive");
    let open = s.mod_updates.remote.open.contains(&section);
    let mut body: Vec<El> = active.iter().map(|r| update_line(s, k, r)).collect();
    if !inactive.is_empty() {
        body.push(fold_row(
            k,
            format!("downloads-updates-{section}"),
            crate::tr_n!(inactive.len(), "{} inactive mod", "{} inactive mods"),
            &section,
            open,
        ));
        if open {
            body.extend(inactive.iter().map(|r| update_line(s, k, r)));
        }
    }
    Some(
        col()
            .key(format!("downloads-updates-{id}"))
            .role("group")
            .label(title.to_owned())
            .w_full()
            .gap(2.0)
            .child(heading(
                k,
                &format!("downloads-updates-{id}-heading"),
                title,
                rows.len(),
                Some(all),
            ))
            .children(body),
    )
}

/// A named mod with Show, to find it in the load order.
fn named_line(
    k: &Kit,
    key: String,
    name: &str,
    said: Option<String>,
    uid: Option<u32>,
    tone: Option<Color>,
) -> El {
    let mut r = row()
        .key(key.clone())
        .role("listitem")
        .label(name.to_owned())
        .w_full()
        .min_h(44.0)
        .gap(8.0)
        .center_y()
        .child(
            text(name.to_owned())
                .font(k.ty.ui_medium)
                .color(k.c.text_base)
                .shrink()
                .truncate()
                .min_w(0.0)
                .help(name.to_owned()),
        )
        .children(said.map(|said| {
            text(said)
                .font(k.ty.text_small)
                .color(tone.unwrap_or(k.c.text_muted))
                .shrink()
                .truncate()
        }))
        .child(el().grow(1.0));
    if let Some(uid) = uid {
        r = r.child(
            quiet(tr("Show"))
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::ModUpdatesShow {
                            name: format!("#{uid}"),
                        },
                    )
                })
                .build(k)
                .key(format!("{key}-show"))
                .label(tr!("Show {}", name)),
        );
    }
    r
}

fn listed_lines(
    k: &Kit,
    prefix: &str,
    rows: &[Listed],
    uids: &HashMap<ModId, (u32, bool)>,
) -> Vec<El> {
    rows.iter()
        .enumerate()
        .map(|(n, row)| {
            let uid = row.mod_id.and_then(|id| uids.get(&id)).map(|&(uid, _)| uid);
            named_line(k, format!("{prefix}-{n}"), &row.name, None, uid, None)
        })
        .collect()
}

/// Checkouts that can't be brought up to date, or asked about at all: only the player can.
fn needs_you(s: &App, k: &Kit, uids: &HashMap<ModId, (u32, bool)>) -> Option<El> {
    let r = &s.mod_updates.remote.report;
    let uid_of = |id: Option<ModId>| id.and_then(|id| uids.get(&id)).map(|&(uid, _)| uid);
    let mut body = Vec::new();
    for c in r.git.iter().filter(|c| c.behind != Some(0)) {
        if let Some(why) = remote::refused(s, &c.id) {
            body.push(named_line(
                k,
                format!("downloads-needs-{}", body.len()),
                &c.name,
                Some(tr!("Can't be brought up to date: {}", why)),
                uid_of(c.mod_id),
                Some(k.c.danger.fg),
            ));
        }
    }
    for u in &r.unchecked {
        body.push(named_line(
            k,
            format!("downloads-needs-{}", body.len()),
            &u.name,
            Some(tr!("Not checked: {}", remote::problem_said(&u.problem))),
            uid_of(u.mod_id),
            Some(k.c.danger.fg),
        ));
    }
    if body.is_empty() {
        return None;
    }
    let n = body.len();
    body.insert(
        0,
        note(
            k,
            "downloads-needs-note".into(),
            tr("RimHub pulls a checkout only forward. Fix what's in its folder, or pull it yourself, then check again.").into(),
        ),
    );
    Some(card(
        k,
        "downloads-needs",
        tr("Needs you"),
        n,
        None,
        Some(k.c.warning.fg),
        body,
    ))
}

/// "From Git": every checkout in the Mods folder, folded until asked for.
fn from_git(s: &App, k: &Kit, uids: &HashMap<ModId, (u32, bool)>) -> Option<El> {
    let r = &s.mod_updates.remote.report;
    if r.git.is_empty() {
        return None;
    }
    let open = s.mod_updates.remote.open.contains("git");
    let fold = fold_row(
        k,
        "downloads-git-fold".into(),
        crate::tr_n!(r.git.len(), "{} checkout", "{} checkouts"),
        "git",
        open,
    );
    let mut body = vec![fold];
    if open {
        for (n, c) in r.git.iter().enumerate() {
            let (said, tone) = match (&c.problem, c.behind) {
                (Some(why), _) => (
                    tr!("Not checked: {}", remote::problem_said(why)),
                    Some(k.c.danger.fg),
                ),
                (None, Some(0)) => (tr("Up to date").into(), None),
                (None, Some(n)) => (
                    crate::tr_n!(
                        usize::try_from(n).unwrap_or(usize::MAX),
                        "{} commit behind",
                        "{} commits behind"
                    ),
                    None,
                ),
                (None, None) => (tr("Not checked yet").into(), None),
            };
            let uid = c.mod_id.and_then(|id| uids.get(&id).map(|&(u, _)| u));
            body.push(named_line(
                k,
                format!("downloads-git-{n}"),
                &c.name,
                Some(said),
                uid,
                tone,
            ));
        }
    }
    Some(card(
        k,
        "downloads-git",
        tr("From Git"),
        r.git.len(),
        None,
        None,
        body,
    ))
}

/// This is the local launch comparison, independent of Hub history or network checks.
fn changed_card(s: &App, k: &Kit, installed: &HashMap<ModId, (u32, bool)>) -> Option<El> {
    use crate::mod_updates::{self, PAGE_SIZE};
    if mod_updates::count(s) == 0 {
        return None;
    }
    let rows = mod_updates::visible_rows(s, installed);
    let count = rows.len();
    let last = count.saturating_sub(1) / PAGE_SIZE;
    let page = s.mod_updates.page.min(last);
    let mut body: Vec<_> = rows
        .iter()
        .skip(page * PAGE_SIZE)
        .take(PAGE_SIZE)
        .map(|r| {
            let source = if r.changed.git { "Git" } else { tr("Workshop") };
            let side = if r.active {
                tr("Active")
            } else {
                tr("Inactive")
            };
            let mut detail = format!("{side} · {source}");
            if let Some(time) = r.changed.now {
                detail.push_str(&format!(" · {}", day_of(time)));
            }
            named_line(
                k,
                format!("downloads-changed-{}", r.uid),
                &r.changed.name,
                Some(detail),
                Some(r.uid),
                None,
            )
        })
        .collect();
    let mut footer = row().w_full().gap(8.0).center_y().flex_wrap();
    if last > 0 {
        for (label, target, key) in [
            (tr("Previous"), page.checked_sub(1), "prev"),
            (tr("Next"), (page < last).then_some(page + 1), "next"),
        ] {
            if let Some(page) = target {
                footer = footer.child(
                    quiet(label)
                        .on_press(move |s: &mut App| act(s, Action::ChangedPage { page }))
                        .build(k)
                        .key(format!("downloads-changed-{key}")),
                );
            }
        }
        footer = footer.child(
            text(format!("{} / {}", page + 1, last + 1))
                .font(k.ty.text_small)
                .color(k.c.text_muted),
        );
    }
    body.push(
        footer.child(el().grow(1.0)).child(
            quiet(tr("Mod activity"))
                .on_press(|s: &mut App| {
                    super::hub::show(
                        s,
                        crate::hub::view::Scope::Installed,
                        crate::hub::view::Since::LastLaunch,
                    )
                })
                .build(k)
                .key("downloads-changed-hub"),
        ),
    );
    Some(card(
        k,
        "downloads-changed",
        tr("Changed since the game last started"),
        count,
        None,
        None,
        body,
    ))
}

/// The Downloads screen's Updates section: the check and what it found, then what changed
/// since the game last started.
pub fn section(s: &App, k: &Kit) -> El {
    let r = &s.mod_updates.remote;
    let rows = remote::shown(s);
    let checking = r.checking();
    let status = if checking {
        tr("Checking for updates…").to_owned()
    } else {
        remote::checked_said(s)
    };
    let installed = rows.iter().filter(|i| i.row.via != Via::Watched).count();
    let check = || {
        Button::new(tr("Check now"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .disabled(checking)
            .on_press(|s: &mut App| act(s, Action::ModUpdatesCheck))
            .build(k)
            .key("downloads-updates-check")
            .help(tr(
                "Checks Steam using Workshop IDs and queries Git remotes. Updates require confirmation.",
            ))
    };

    let waits = remote::steam_waits(s).then(|| {
        row()
            .key("downloads-steam-waits")
            .w_full()
            .gap(8.0)
            .center_y()
            .flex_wrap()
            .child(chip(
                k,
                "downloads-steam-waits-chip".into(),
                tr("Steam is not running: the updates wait for it").into(),
                Tone::Warn,
                &lucide::CLOCK,
            ))
            .child(
                quiet(tr("Start Steam"))
                    .variant(ButtonVariant::Neutral)
                    .on_press(|s: &mut App| act(s, Action::ModUpdatesStartSteam))
                    .build(k)
                    .key("downloads-start-steam"),
            )
    });

    let uids = remote::installed(s);
    let of = |g: Group| -> Vec<&Shown> {
        rows.iter()
            .filter(|i| i.row.via.group() == Some(g))
            .collect()
    };
    let mut parts: Vec<El> = Vec::new();
    parts.extend(group(s, k, Group::Steam, &of(Group::Steam)));
    parts.extend(group(s, k, Group::SteamCmd, &of(Group::SteamCmd)));
    parts.extend(group(s, k, Group::Git, &of(Group::Git)));
    let watched: Vec<&Shown> = rows.iter().filter(|i| i.row.via == Via::Watched).collect();
    if !watched.is_empty() {
        parts.push(
            col()
                .key("downloads-updates-watched")
                .role("group")
                .label(tr("Watched on the Workshop"))
                .w_full()
                .gap(2.0)
                .child(heading(
                    k,
                    "downloads-updates-watched-heading",
                    tr("Watched on the Workshop"),
                    watched.len(),
                    None,
                ))
                .children(watched.iter().map(|i| update_line(s, k, i))),
        );
    }
    parts.extend(needs_you(s, k, &uids));
    let report = &r.report;
    if !report.unknown.is_empty() {
        let mut body = vec![note(
            k,
            "downloads-unknown-note".into(),
            tr("These mods in the game's Mods folder were not downloaded by RimHub, so which version they are is not known.").into(),
        )];
        body.extend(listed_lines(k, "downloads-unknown", &report.unknown, &uids));
        let again = quiet(tr("Download again"))
            .on_press(|s: &mut App| act(s, Action::ModUpdatesTrack))
            .build(k)
            .key("downloads-unknown-track")
            .label(tr("Download again with SteamCMD"))
            .help(tr("Future checks use the recorded version."));
        parts.push(card(
            k,
            "downloads-unknown",
            tr("Version not known"),
            report.unknown.len(),
            Some(again),
            None,
            body,
        ));
    }
    if !report.unlisted.is_empty() {
        let mut body = vec![note(
            k,
            "downloads-unlisted-note".into(),
            tr("Steam does not report updates for unlisted mods.").into(),
        )];
        body.extend(listed_lines(
            k,
            "downloads-unlisted",
            &report.unlisted,
            &uids,
        ));
        parts.push(card(
            k,
            "downloads-unlisted",
            tr("Unlisted on the Workshop"),
            report.unlisted.len(),
            None,
            None,
            body,
        ));
    }
    parts.extend(from_git(s, k, &uids));

    let said = match (&report.problem, report.checked, rows.is_empty()) {
        (Some(why), _, _) => Some((tr!("Steam update check failed: {}", why), k.c.warning.fg)),
        (None, None, _) if !checking && !s.settings.prefs.mod_checks => Some((
            tr("Automatic update checks are off.").to_owned(),
            k.c.text_faint,
        )),
        (None, Some(_), true) if !checking && parts.is_empty() => Some((
            tr("Every mod checked is up to date").to_owned(),
            k.c.text_faint,
        )),
        _ => None,
    };
    let changed = changed_card(s, k, &uids);
    // With nothing to list, the check is the one thing to do, in the middle.
    let bare = parts.is_empty() && changed.is_none() && waits.is_none();
    let head = row()
        .key("downloads-updates-head")
        .w_full()
        .min_h(36.0)
        .gap(10.0)
        .center_y()
        .flex_wrap()
        .child(atlas::heading("downloads-updates-title", tr("Mod updates")))
        .children((installed > 0).then(|| {
            rune_kit::Badge::new(installed.to_string())
                .variant(rune_kit::BadgeVariant::Accent)
                .build(k)
                .key("downloads-updates-count")
        }))
        .child(
            text(status)
                .key("downloads-updates-status")
                .role("status")
                .font(k.ty.text_small)
                .color(if checking {
                    k.c.text_accent
                } else {
                    k.c.text_faint
                })
                .shrink()
                .truncate(),
        )
        .child(el().grow(1.0))
        .children((!bare).then(check));
    let page = super::downloads::page()
        .key("downloads-updates")
        .role("region")
        .label(tr("Mod updates"))
        .child(head);
    if bare {
        let said = said.map_or_else(|| tr("No updates to show").to_owned(), |(said, _)| said);
        return page.child(super::downloads::empty(
            "downloads-updates-note",
            &lucide::CHECK,
            said,
            Some(check()),
        ));
    }
    let content = col()
        .key("downloads-updates-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        // Clear of the scroll bar.
        .pr(14.0)
        .gap(14.0)
        .children(changed)
        .children(waits)
        .children(said.map(|(said, tone)| {
            text(said)
                .key("downloads-updates-note")
                .font(k.ty.text_small)
                .color(tone)
                .w_full()
                .wrap()
        }))
        .children((!parts.is_empty()).then(|| {
            col()
                .key("downloads-updates-list")
                .w_full()
                .gap(14.0)
                .children(parts)
        }));
    page.child(super::downloads::scrolling(content, k))
}
