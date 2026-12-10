//! The Downloads panel: three sections (the queue and the paste box, mod updates, and
//! replacements), each with the whole height and a scroll bar of its own.
//!
//! A row has one line of what it is, a chip for how it stands, at most one button of its own and
//! a ⋯ menu (`mod_menu`) for the rest.

use crate::language::tr;
use crate::tr;
use std::borrow::Cow;

use rimstack_core::base::translate::named;
use rune::{El, GrowthSpec, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit,
    Progress, ScrollBar as _, ScrollBarStyle, SegmentedControl, TextArea,
};

use super::{act, lucide, surfaces};
use crate::app::{Action, App};
use crate::downloads::{Entry, Kind, Pasted, Section, Standing, State};
use crate::layout::Screen;
use crate::mod_menu::Wanted;
use crate::model::Side;

const ROW: f32 = 60.0;
const REPLACEMENT_ROW: f32 = 48.0;
/// As wide as a section gets: past this a row's name and its button drift apart.
const WIDE: f32 = 1080.0;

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
    let content = match s.downloads.section {
        Section::Queue => queue_section(s, k),
        Section::Updates => super::updates::section(s, k),
        Section::Replacements => replacements_section(s, k),
    };
    col()
        .key("downloads")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .fill(surfaces().win)
        .child(
            row()
                .key("downloads-head")
                .w_full()
                .max_w(WIDE)
                .px(16.0)
                .pt(14.0)
                .pb(4.0)
                .child(sections(s, k)),
        )
        .child(content)
}

/// The sections to pick from, each with how much is in it.
fn sections(s: &App, k: &Kit) -> El {
    let updates = crate::mod_updates::remote::shown(s)
        .iter()
        .filter(|i| i.row.via != crate::mod_updates::remote::Via::Watched)
        .count();
    let counts = [s.downloads.entries.len(), updates, replaced(s).len()];
    let mut control = SegmentedControl::new(
        &Section::ALL.map(|section| tr(section.label()).to_owned()),
        Section::ALL.iter().position(|&p| p == s.downloads.section),
    )
    .label(tr("Downloads sections"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| {
        act(
            s,
            Action::DownloadsSection {
                section: Section::ALL[i],
            },
        )
    });
    for (i, (count, section)) in counts.into_iter().zip(Section::ALL).enumerate() {
        if count > 0 {
            control = control.trailing(
                i,
                Badge::new(count.to_string())
                    .variant(BadgeVariant::Subtle)
                    .build(k)
                    .key(format!("downloads-count-{}", section.key())),
            );
        }
    }
    control.build(k).key("downloads-sections")
}

/// A section's column under the picker: as tall as the window leaves, its parts scrolling.
pub(super) fn page() -> El {
    col()
        .w_full()
        .max_w(WIDE)
        .grow(1.0)
        .min_h(0.0)
        .px(16.0)
        .pt(8.0)
        .pb(16.0)
        .gap(10.0)
}

/// A scroll area whose bar always shows, so it's plain there's more below.
pub(super) fn scrolling(viewport: El, k: &Kit) -> El {
    viewport
        .scroll(ScrollSpec::default())
        .scroll_bar_styled(ScrollBarStyle::from_kit(k).always_visible())
}

/// The framed surface a list sits in.
fn framed(k: &Kit) -> El {
    col()
        .min_h(0.0)
        .fill(surfaces().panel)
        .radius(8.0)
        .border(1.0, k.c.border_weak)
}

/// A section's only words when there's nothing in it, and the one thing to do about it.
pub(super) fn empty(key: &str, said: String, action: Option<El>, k: &Kit) -> El {
    col()
        .w_full()
        .grow(1.0)
        .center()
        .gap(12.0)
        .padding(24.0)
        .child(
            text(said)
                .key(key.to_owned())
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .max_w(440.0)
                .wrap(),
        )
        .children(action)
}

/// The app's pill, as the rest of the screens use it.
pub(super) fn pill(key: impl Into<String>, label: &str, action: Action, k: &Kit) -> El {
    Button::new(label.to_owned())
        .control_size(ControlSize::Small)
        .variant(ButtonVariant::Neutral)
        .on_press(move |s: &mut App| act(s, action.clone()))
        .build(k)
        .key(key.into())
}

/// A row's ⋯, opening the entries `mod_menu` has for `wanted` (see `menus::open_wanted`).
pub(super) fn more(key: String, name: &str, wanted: Wanted, k: &Kit) -> El {
    let said = tr!("More actions for {}", name);
    IconButton::new(&lucide::ELLIPSIS)
        .variant(IconButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .label(said.clone())
        .help(said)
        .build(k)
        .key(key)
        .on_press_tx(move |s: &mut App, tx: &mut Tx| {
            s.mod_menu.wanted = Some(wanted);
            super::open_pending(s, tx);
        })
}

fn queue_section(s: &App, k: &Kit) -> El {
    let add = col()
        .key("downloads-top")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(16.0)
        .gap(14.0)
        .child(
            col()
                .gap(4.0)
                .child(
                    text(tr("Add mods"))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base),
                )
                .child(
                    text(tr("Workshop links, IDs, collections, or Git URLs"))
                        .font(k.ty.small)
                        .color(k.c.text_faint)
                        .w_full()
                        .wrap(),
                ),
        )
        .child(paste_box(s, k))
        .children(understood(s, k))
        .child(start_row(s, k))
        .child(steamcmd_card(s, k));
    page().child(
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(12.0)
            .child(
                framed(k)
                    .w_frac(0.36)
                    .min_w(280.0)
                    .max_w(400.0)
                    .h_full()
                    .child(scrolling(add, k)),
            )
            .child(framed(k).grow(1.0).min_w(0.0).h_full().child(queue(s, k))),
    )
}

/// Whether SteamCMD is here, and getting it.
fn steamcmd_card(s: &App, k: &Kit) -> El {
    let state = &s.steamcmd;
    let installable = crate::steamcmd::State::installable() && state.found == Some(false);
    let says = if state.asking {
        tr("Downloads SteamCMD from Valve into RimHub's own folder, and nowhere else.")
    } else if state.found == Some(true) {
        tr("Installed. Mods can be fetched without subscribing.")
    } else if state.busy() && state.found == Some(false) {
        tr("Installing SteamCMD…")
    } else {
        tr("Fetches a mod without subscribing.")
    };
    let mut buttons = row().gap(8.0).flex_wrap();
    if state.asking {
        buttons = buttons
            .child(
                Button::new(tr("Install"))
                    .control_size(ControlSize::Small)
                    .variant(ButtonVariant::Submit)
                    .on_press(|s: &mut App| act(s, Action::SteamCmdInstall))
                    .build(k)
                    .key("downloads-steamcmd-confirm"),
            )
            .child(pill(
                "downloads-steamcmd-cancel",
                tr("Cancel"),
                Action::SteamCmdCancel,
                k,
            ));
    } else {
        if installable && !state.busy() && state.dir.is_some() {
            buttons = buttons.child(pill(
                "downloads-steamcmd-install",
                tr("Install SteamCMD…"),
                Action::SteamCmdAsk,
                k,
            ));
        }
        if state.found != Some(true) {
            buttons = buttons.child(
                pill(
                    "downloads-steamcmd-help",
                    tr("Instructions"),
                    Action::SteamCmdHelp,
                    k,
                )
                .help(crate::steamcmd::INSTRUCTIONS),
            );
        }
    }
    col()
        .key("downloads-steamcmd")
        .role("group")
        .label("SteamCMD")
        .w_full()
        .gap(8.0)
        .padding(12.0)
        .radius(8.0)
        .border(1.0, k.c.border_weak)
        .child(
            text("SteamCMD")
                .font(k.ty.small_medium)
                .color(k.c.text_muted),
        )
        .child(
            text(says)
                .font(k.ty.small)
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        )
        .child(buttons)
}

/// Installed mods the community data names a newer mod for.
fn replaced(s: &App) -> Vec<u32> {
    Side::ALL
        .into_iter()
        .flat_map(|side| s.mods.list(side).iter().copied())
        .filter(|&u| crate::community::replacement(s, u).is_some())
        .collect()
}

/// How a suggested replacement stands.
#[derive(Clone, Copy, Hash)]
struct Suggested {
    uid: u32,
    have: bool,
    queued: bool,
}

fn replacements_section(s: &App, k: &Kit) -> El {
    use crate::tr_n;

    let old: Vec<Suggested> = replaced(s)
        .into_iter()
        .filter_map(|uid| {
            let new = crate::community::replacement(s, uid)?;
            Some(Suggested {
                uid,
                have: s.downloads.installed.contains(&new.workshop_id),
                queued: s.downloads.is_queued(&new.workshop_id),
            })
        })
        .collect();
    let ignored = s.settings.prefs.replacements_ignored.len();
    let again = || {
        pill(
            "downloads-replacements-again",
            &tr_n!(ignored, "{} ignored", "{} ignored"),
            Action::ReplacementIgnore { name: None },
            k,
        )
        .help(tr("Suggest them again"))
    };
    let region = page()
        .key("downloads-replacements")
        .role("region")
        .label(tr("Replacements"));
    if old.is_empty() {
        let unknown = s
            .community
            .replacements_on(&s.settings.prefs.databases_off)
            .is_none();
        let (said, action) = if unknown {
            (
                tr("Replacements for abandoned mods come with the community data."),
                pill(
                    "downloads-replacements-fetch",
                    tr("Download community data"),
                    Action::CommunityFetch,
                    k,
                ),
            )
        } else if ignored > 0 {
            (
                tr("No installed mod has a newer replacement to suggest."),
                again(),
            )
        } else {
            (
                tr("No installed mod has a newer replacement to suggest."),
                pill(
                    "downloads-replacements-mods",
                    tr("Show mods"),
                    Action::Screen {
                        screen: Screen::Mods,
                    },
                    k,
                ),
            )
        };
        return region.child(empty(
            "downloads-replacements-empty",
            said.to_owned(),
            Some(action),
            k,
        ));
    }
    let head = row()
        .key("downloads-replacements-head")
        .w_full()
        .h(28.0)
        .center_y()
        .gap(8.0)
        .child(
            text(tr_n!(
                old.len(),
                "{} mod has a replacement",
                "{} mods have a replacement"
            ))
            .font(k.ty.ui_medium)
            .color(k.c.text_base)
            .shrink()
            .truncate(),
        )
        .child(el().grow(1.0))
        .children((ignored > 0).then(again));
    let kit = k.clone();
    let version = (old.clone(), s.settings.prefs.language.clone());
    let len = old.len();
    let keys = old.clone();
    let rows = col()
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version(version)
        .virtual_rows(
            len,
            REPLACEMENT_ROW,
            move |_: &App, i| Cow::Owned(format!("downloads-replacement-row-{}", keys[i].uid)),
            move |s: &App, i| replacement_row(s, old[i], &kit),
        );
    let list = col()
        .key("downloads-replacements-list")
        .role("list")
        .label(tr("Replacements"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(rows);
    region
        .child(head)
        .child(framed(k).w_full().grow(1.0).child(scrolling(list, k)))
}

fn replacement_row(s: &App, item: Suggested, k: &Kit) -> El {
    let Suggested { uid, have, queued } = item;
    let (Some(m), Some(new)) = (s.mods.get(uid), crate::community::replacement(s, uid)) else {
        return el().h(REPLACEMENT_ROW);
    };
    let name = format!("#{uid}");
    let (status, tone) = if have {
        (tr("Installed"), BadgeVariant::Success)
    } else if queued {
        (tr("Queued"), BadgeVariant::Accent)
    } else {
        (tr("Not installed"), BadgeVariant::Subtle)
    };
    let says = format!("{} → {}", m.name, new.name);
    let button = if have || queued {
        pill(
            format!("downloads-replacement-{uid}-show"),
            tr("Show old mod"),
            Action::ReplacementShow { name },
            k,
        )
    } else {
        pill(
            format!("downloads-replacement-{uid}-add"),
            tr("Add"),
            Action::ReplacementAdd { name },
            k,
        )
    };
    row()
        .key(format!("downloads-replacement-{uid}"))
        .role("listitem")
        .label(format!("{says}, {status}"))
        .w_full()
        .h(REPLACEMENT_ROW)
        .pl(14.0)
        // Clear of the scroll bar.
        .pr(18.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak.alpha(0.5))
        .hover(k.c.hover)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .child(
                    text(m.name.clone())
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        // The suggestion gives way first: the mod you have is how you find it.
                        .max_w(300.0)
                        .truncate()
                        .shrink_by(0.0),
                )
                .child(
                    text(format!("→ {}", new.name))
                        .font(k.ty.ui)
                        .color(k.c.text_muted)
                        .shrink()
                        .truncate(),
                )
                .help(says),
        )
        .child(Badge::new(status).variant(tone).build(k))
        // One width, so chips and buttons line up down the list.
        .child(row().min_w(112.0).justify_end().child(button))
        .child(more(
            format!("downloads-replacement-{uid}-more"),
            &m.name,
            Wanted::Replacement(uid),
            k,
        ))
}

/// Settings' Mod updates section: checks by themselves, how often, and the last check.
pub fn update_settings(s: &App, k: &Kit) -> El {
    use crate::mod_updates::remote::{self, EVERY};
    use rune_kit::Switch;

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

pub(super) fn changed_card(s: &App, k: &Kit) -> Option<El> {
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
                    .child(pill(
                        format!("downloads-changed-show-{uid}"),
                        tr("Show"),
                        Action::ChangedShow { uid },
                        k,
                    ))
                    .children((!changed.git).then(|| {
                        more(
                            format!("downloads-changed-more-{uid}"),
                            &changed.name,
                            Wanted::Changed(uid),
                            k,
                        )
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
            .padding(12.0)
            .gap(8.0)
            .radius(8.0)
            .border(1.0, k.c.border_weak)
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
            .child(contents.key(format!("downloads-changed-page-{page}")))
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
    text(tr(kind.label()))
        .font(k.ty.text_xsmall_medium)
        .color(match kind {
            Kind::Git => k.c.warning.fg,
            Kind::Collection => k.c.text_accent,
            _ => k.c.text_muted,
        })
        .w(72.0)
        .min_w(72.0)
        .truncate()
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
        .h(48.0)
        .px(14.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(text(tr("Queue")).font(k.ty.ui_medium).color(k.c.text_base))
        .child(
            text(d.entries.len().to_string())
                .font(k.ty.small)
                .color(k.c.text_faint),
        )
        .child(el().grow(1.0))
        .child(
            Button::new(tr("Clear finished"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(finished == 0)
                .on_press(|s: &mut App| act(s, Action::DownloadsClearFinished))
                .build(k)
                .key("downloads-clear"),
        );
    if d.entries.is_empty() {
        let browse = pill(
            "downloads-browse",
            tr("Browse the Workshop"),
            Action::Screen {
                screen: Screen::Workshop,
            },
            k,
        );
        return col()
            .key("downloads-queue")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(heading)
            .child(empty(
                "downloads-empty",
                tr("Downloads show here, with how far each one is").to_owned(),
                Some(browse),
                k,
            ));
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
    let list = col()
        .key("downloads-queue")
        .role("list")
        .label(tr("Download queue"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(rows);
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(heading)
        .child(scrolling(list, k))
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
    // One button of the row's own: what's most likely wanted next. Showing an inactive mod
    // that can be activated goes behind the ⋯.
    let mut menu = None;
    let primary = match (&e.state, installed) {
        (State::Failed { .. } | State::Cancelled, _) => Some(pill(
            format!("download-{id}-retry"),
            tr("Retry"),
            Action::DownloadsRetry { id },
            k,
        )),
        (_, Some((Side::Inactive, name))) => {
            menu = Some(more(
                format!("download-{id}-more"),
                &e.title,
                Wanted::Download(id),
                k,
            ));
            Some(pill(
                format!("download-{id}-activate"),
                tr("Activate"),
                Action::Activate { name },
                k,
            ))
        }
        (_, Some((Side::Active, name))) => Some(
            Button::new(tr("Show"))
                .variant(ButtonVariant::Neutral)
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
                .key(format!("download-{id}-show")),
        ),
        _ => None,
    };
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
    let (cancel_label, cancel_help) = match (e.state.finished(), e.kind) {
        (true, _) => (tr("Remove"), tr("Take it off the list")),
        (false, Kind::Unsubscribe) => (tr("Cancel"), tr("Keep this subscription")),
        (false, _) => (tr("Cancel"), tr("Stop this download")),
    };
    let cancel = Button::new(cancel_label)
        .variant(ButtonVariant::Neutral)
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
        .pl(if e.from.is_some() { 30.0 } else { 14.0 })
        .pr(18.0)
        .gap(10.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak.alpha(0.5))
        .hover(k.c.hover)
        .child(row().w(92.0).child(queue_chip(e, k)))
        .child(
            col()
                .gap(3.0)
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(e.title.clone())
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .w_full()
                        .truncate(),
                )
                .child(
                    text(line.clone())
                        .key(format!("download-{id}-line"))
                        .font(k.ty.small)
                        .color(tone)
                        .w_full()
                        .truncate(),
                )
                .help(format!("{}\n{line}", e.title)),
        )
        .child(status)
        .children(primary)
        .children(menu)
        .child(cancel)
}

/// What a queue row does, as a small muted chip.
fn queue_chip(e: &Entry, k: &Kit) -> El {
    let said = match (e.kind, e.update) {
        (Kind::Unsubscribe, _) => Kind::Unsubscribe.label(),
        (_, true) => named("Update"),
        (Kind::Collection, _) => Kind::Collection.label(),
        _ => named("Download"),
    };
    Badge::new(tr(said))
        .variant(BadgeVariant::Subtle)
        .build(k)
        .key(format!("download-{}-kind", e.id))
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
