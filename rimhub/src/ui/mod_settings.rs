//! The Mod settings panel (every settings file on one line, filtered to the ones whose mod is
//! off or gone) and the Details view's Settings tab (the selected mod's files, one shown as
//! XML). Both read; the one change is "Set aside…" on a file whose mod isn't installed (`write`).

use std::borrow::Cow;

use rune::{El, GrowthSpec, ScrollSpec, col, el, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit,
    ScrollBar,
};

use crate::app::{Action, App};
use crate::language::tr;
use crate::mod_settings::scan::{MOST_BYTES, Problem};
use crate::mod_settings::{Filter, Listed, Source, Status, listed, of_selected, on_show};
use crate::{tr, tr_n};

use super::{act, empty, lucide};

/// A file's row in the panel.
const ROW: f32 = 32.0;
/// A line of XML, and the height of the box it scrolls in.
const LINE: f32 = 18.0;
const XML: f32 = 360.0;
/// A longer line is cut: nobody reads past this in a panel.
const LINE_CHARS: usize = 400;

fn size(bytes: u64) -> String {
    crate::textures::bytes_said(bytes)
}

fn when(modified: u64) -> String {
    match modified {
        0 => tr("Unknown date").into(),
        at => crate::launches::relative(at, crate::launches::now()),
    }
}

fn chip(status: Status, k: &Kit) -> Option<El> {
    let says = match status {
        Status::Active => return None,
        Status::Off => tr("Off"),
        Status::NotInstalled => tr("Not installed"),
    };
    Some(row().child(Badge::new(says).variant(BadgeVariant::Subtle).build(k)))
}

fn note(key: &'static str, says: String, k: &Kit) -> El {
    text(says)
        .key(key)
        .font(k.ty.small)
        .color(k.c.text_muted)
        .wrap()
}

/// Why the folder buttons are greyed out, or what they do.
fn folder_help(s: &App, does: &str) -> String {
    match s.mod_settings.source {
        Source::Folder(_) => tr(does).into(),
        _ => tr("Made-up settings have no folder: start with --installed").into(),
    }
}

fn real(s: &App) -> bool {
    matches!(s.mod_settings.source, Source::Folder(_))
}

fn read_button(s: &App, k: &Kit) -> El {
    IconButton::new(&lucide::REFRESH)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr("Read again"))
        .disabled(s.mod_settings.is_scanning())
        .on_press(|s: &mut App| act(s, Action::ModSettingsScan))
        .build(k)
        .key("mod-settings-read")
        .help(tr("Read the settings folder again, after playing"))
}

fn folder_button(s: &App, key: &'static str, k: &Kit) -> El {
    Button::new(tr("Open Config folder"))
        .icon(&lucide::FOLDER)
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(!real(s))
        .on_press(|s: &mut App| act(s, Action::ModSettingsOpenFolder))
        .build(k)
        .key(key)
        .help(folder_help(s, "Open the folder the game keeps settings in"))
}

/// For a file whose mod isn't installed: moves it out of Config, after a question.
fn aside_button(s: &App, key: String, file: String, k: &Kit) -> El {
    Button::new(tr("Set aside…"))
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(!real(s))
        .on_press(move |s: &mut App| act(s, Action::ModSettingsSetAsideAsk { file: file.clone() }))
        .build(k)
        .key(key)
        .help(if real(s) {
            tr("Move this file out of the game's Config folder; History can put it back")
        } else {
            tr("Made-up settings have no folder: start with --installed")
        })
}

fn copy_button(s: &App, key: String, file: String, k: &Kit) -> El {
    IconButton::new(&lucide::COPY)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr("Copy path"))
        .disabled(!real(s))
        .on_press(move |s: &mut App| act(s, Action::ModSettingsCopyPath { file: file.clone() }))
        .build(k)
        .key(key)
        .help(folder_help(s, "Copy path"))
}

pub fn body(s: &App, k: &Kit) -> El {
    let blank = |says: &str, hint: Option<&str>| {
        empty::state("mod-settings-empty", &lucide::WRENCH, says, hint, k)
    };
    match &s.mod_settings.read {
        None => return blank("Reading mod settings…", None),
        Some(Err(failed)) => return blank(&failed.said(), None).child(read_button(s, k)),
        Some(Ok(files)) if files.is_empty() => {
            return blank(
                "No mod has saved settings yet",
                Some("The game makes a mod's file the first time you change its options in game."),
            )
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(read_button(s, k))
                    .child(folder_button(s, "mod-settings-folder", k)),
            );
        }
        Some(Ok(_)) => {}
    }
    let files = s.mod_settings.files();
    let total: u64 = files.iter().map(|f| f.bytes).sum();
    let summary = format!(
        "{} · {}",
        tr_n!(files.len(), "{} file", "{} files"),
        size(total)
    );
    let header = row()
        .key("mod-settings-header")
        .w_full()
        .h(36.0)
        .pl(12.0)
        .pr(6.0)
        .gap(6.0)
        .center_y()
        .child(
            text(summary)
                .key("mod-settings-summary")
                .font(k.ty.small_medium)
                .color(k.c.text_base)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(folder_button(s, "mod-settings-folder", k))
        .child(read_button(s, k));
    let counts = {
        let all = &listed(s).all;
        Filter::ALL.map(|f| all.iter().filter(|l| f.takes(l.status)).count())
    };
    let pills = Filter::ALL.into_iter().zip(counts).fold(
        row()
            .key("mod-settings-filters")
            .role("tablist")
            .label(tr("Which files to list"))
            .w_full()
            .px(12.0)
            .pb(8.0)
            .gap(6.0)
            .flex_wrap()
            .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak),
        |pills, (f, n)| pills.child(pill(s, f, n, k)),
    );
    col()
        .key("mod-settings")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(header)
        .child(pills)
        .child(list(s, k))
}

fn pill(s: &App, f: Filter, n: usize, k: &Kit) -> El {
    let on = s.mod_settings.filter == f;
    let says = format!("{} {}", tr(f.label()), n);
    let pill = row()
        .key(format!("mod-settings-filter-{}", f.key()))
        .role("tab")
        .label(says.clone())
        .a11y_selected(on)
        .focusable(true)
        .h(24.0)
        .px(10.0)
        .center()
        .radius(12.0)
        .child(
            text(says)
                .font(if on { k.ty.small_medium } else { k.ty.small })
                .color(if on { k.c.text_strong } else { k.c.text_muted }),
        )
        .on_press(move |s: &mut App| act(s, Action::ModSettingsFilter { show: f }));
    match on {
        true => pill.fill(k.c.layer_02).border(1.0, k.c.border_base),
        false => pill.border(1.0, k.c.border_weak).hover(k.c.hover),
    }
}

fn list(s: &App, k: &Kit) -> El {
    let n = listed(s).shown.len();
    if n == 0 {
        let says = match s.mod_settings.filter {
            Filter::NotInstalled => tr("Every file's mod is installed"),
            _ => tr("Every installed mod with settings is on"),
        };
        return col()
            .key("mod-settings-none")
            .w_full()
            .grow(1.0)
            .center()
            .padding(16.0)
            .child(text(says).font(k.ty.ui).color(k.c.text_muted).wrap());
    }
    let kit = k.clone();
    let at = |s: &App, i: usize| {
        let cache = listed(s);
        cache.shown.get(i).map(|&at| cache.all[at].clone())
    };
    let rows = col()
        .key("mod-settings-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((
            s.mod_settings.revision,
            s.mods.revision(),
            s.selected,
            s.settings.prefs.language.as_deref(),
        ))
        .virtual_rows(
            n,
            ROW,
            move |s: &App, i| {
                let name = at(s, i).map(|l| s.mod_settings.files()[l.at].name.clone());
                Cow::Owned(format!("mod-settings-file-{}", name.unwrap_or_default()))
            },
            move |s: &App, i| match at(s, i) {
                Some(listed) => file_row(s, &listed, &kit),
                None => el().h(ROW),
            },
        );
    col()
        .key("mod-settings-list")
        .role("list")
        .label(tr("Mod settings"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(rows)
        .scroll_bar(k)
}

fn file_row(s: &App, l: &Listed, k: &Kit) -> El {
    let file = &s.mod_settings.files()[l.at];
    let name = file.name.clone();
    let known = l.uid.is_some();
    let selected = known && l.uid == s.selected;
    let mut r = row()
        .key(format!("mod-settings-file-{name}"))
        .role("listitem")
        .label(match l.status {
            Status::Active => tr!("{}: {}", l.name, l.class),
            Status::Off => tr!("{}: {}, off", l.name, l.class),
            Status::NotInstalled => tr!("{}: {}, not installed", l.name, l.class),
        })
        .a11y_selected(selected)
        .w_full()
        .h(ROW)
        .pl(12.0)
        .pr(6.0)
        .gap(8.0)
        .center_y()
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .clip_rounded(0.0)
                .child(
                    text(l.name.clone())
                        .font(k.ty.small_medium)
                        .color(if known { k.c.text_base } else { k.c.text_muted })
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(l.class.clone())
                        .font(k.ty.small)
                        .color(k.c.text_faint)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                ),
        )
        .children(chip(l.status, k))
        .child(
            row().w(58.0).justify_end().child(
                text(size(file.bytes))
                    .font(k.ty.small)
                    .color(k.c.text_muted),
            ),
        )
        .child(
            row().w(84.0).justify_end().child(
                text(when(file.modified))
                    .font(k.ty.small)
                    .color(k.c.text_faint)
                    .truncate(),
            ),
        )
        .children(
            (l.status == Status::NotInstalled)
                .then(|| aside_button(s, format!("mod-settings-aside-{name}"), name.clone(), k)),
        )
        .child(copy_button(
            s,
            format!("mod-settings-copy-{name}"),
            name.clone(),
            k,
        ));
    if selected {
        r = r.fill(k.c.layer_02);
    }
    // A file whose mod isn't listed has no Details to show it in.
    if known {
        r = r
            .hover(k.c.hover)
            .focusable(true)
            .on_press(move |s: &mut App| act(s, Action::ModSettingsShow { file: name.clone() }));
    }
    r
}

/// The Details view's Settings tab, for the selected mod.
pub fn tab(s: &App, k: &Kit) -> El {
    let tab = col().key("details-settings").w_full().gap(10.0);
    match &s.mod_settings.read {
        None => {
            return tab.child(note(
                "details-settings-note",
                tr("Reading mod settings…").into(),
                k,
            ));
        }
        Some(Err(failed)) => {
            return tab.child(note("details-settings-note", failed.said(), k));
        }
        Some(Ok(_)) => {}
    }
    let of = of_selected(s);
    let Some(at) = on_show(s) else {
        return tab
            .child(note(
                "details-settings-note",
                tr("This mod has no saved settings. The game makes the file the first time you change its options in game.").into(),
                k,
            ))
            .child(row().child(folder_button(s, "details-settings-folder", k)));
    };
    let files = s.mod_settings.files();
    let file = &files[at];
    let off = of.iter().any(|l| l.status == Status::Off).then(|| {
        note(
            "details-settings-off",
            tr("This mod is off; its settings are kept for when it's on").into(),
            k,
        )
    });
    let several = (of.len() > 1).then(|| {
        of.iter().fold(
            col()
                .key("details-settings-files")
                .role("listbox")
                .label(tr("This mod's settings files"))
                .w_full()
                .gap(2.0),
            |list, l| {
                let name = files[l.at].name.clone();
                let on = l.at == at;
                let pick = row()
                    .key(format!("details-settings-file-{name}"))
                    .role("option")
                    .label(l.class.clone())
                    .a11y_selected(on)
                    .focusable(true)
                    .w_full()
                    .h(26.0)
                    .px(8.0)
                    .gap(8.0)
                    .center_y()
                    .radius(5.0)
                    .child(
                        text(l.class.clone())
                            .font(if on { k.ty.small_medium } else { k.ty.small })
                            .color(if on { k.c.text_strong } else { k.c.text_muted })
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        text(size(files[l.at].bytes))
                            .font(k.ty.small)
                            .color(k.c.text_faint),
                    )
                    .on_press(move |s: &mut App| {
                        act(s, Action::ModSettingsShow { file: name.clone() })
                    });
                list.child(match on {
                    true => pick.fill(k.c.layer_02),
                    false => pick.hover(k.c.hover),
                })
            },
        )
    });
    let meta = col()
        .w_full()
        .gap(2.0)
        .child(
            text(file.name.clone())
                .key("details-settings-name")
                .font(k.ty.small_medium)
                .color(k.c.text_base)
                .w_full()
                .truncate(),
        )
        .child(
            text(format!("{} · {}", size(file.bytes), when(file.modified)))
                .font(k.ty.small)
                .color(k.c.text_faint),
        );
    let buttons = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(folder_button(s, "details-settings-folder", k))
        .child(copy_button(
            s,
            "details-settings-copy".into(),
            file.name.clone(),
            k,
        ));
    tab.children(off)
        .children(several)
        .child(meta)
        .child(buttons)
        .child(xml(s, &file.name, k))
}

fn xml(s: &App, file: &str, k: &Kit) -> El {
    let says = |says: String| note("details-settings-problem", says, k);
    let view = s.mod_settings.view.as_ref().filter(|v| v.file == file);
    let lines = match view.map(|v| &v.text) {
        None => return says(tr("Reading…").into()),
        Some(Err(Problem::TooLarge)) => {
            return says(tr!("Too large to show (over {})", size(MOST_BYTES)));
        }
        Some(Err(Problem::Unreadable(why))) => {
            return says(tr!("This file can't be read: {}", why));
        }
        Some(Ok(lines)) => lines,
    };
    let kit = k.clone();
    let rows = col()
        .key("details-settings-lines")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((s.mod_settings.revision, file))
        .virtual_rows(
            lines.len(),
            LINE,
            |_: &App, i| Cow::Owned(format!("details-settings-line-{i}")),
            move |s: &App, i| {
                let line = s
                    .mod_settings
                    .view
                    .as_ref()
                    .and_then(|v| v.text.as_ref().ok()?.get(i))
                    .map_or(String::new(), |l| l.chars().take(LINE_CHARS).collect());
                row().w_full().h(LINE).px(8.0).center_y().child(
                    text(line)
                        .font(kit.ty.mono)
                        .color(kit.c.text_base)
                        .shrink()
                        .truncate(),
                )
            },
        );
    col()
        .key("details-settings-xml")
        .role("document")
        .label(tr("Settings file, read-only"))
        .focusable(true)
        .w_full()
        .h((lines.len() as f32 * LINE + 12.0).min(XML))
        .py(6.0)
        .radius(6.0)
        .fill(k.c.bg_deep)
        .border(1.0, k.c.border_weak)
        .scroll(ScrollSpec::default())
        .child(rows)
        .scroll_bar(k)
}
