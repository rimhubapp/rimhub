//! The Mod config screen, in Atlas: a searchable index of the settings files on the left (grouped
//! by whether their mod is on), and the open file's editor beside it: structured rows or the raw
//! XML. A change is unsaved until Save, which goes through `write`; while it's unsaved the editor
//! keeps a dirty bar with what Save would write and where the file's backup goes.
//!
//! The Details view's Settings tab shows the same editor for the selected mod's file, in its own
//! geometry (`tab`), so the Mods screen keeps its look.

use std::borrow::Cow;

use rune::{El, GrowthSpec, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, ScrollBar, Switch,
    TextInput,
};

use crate::app::{Action, App};
use crate::language::tr;
use crate::mod_settings::scan::{MOST_BYTES, Problem};
use crate::mod_settings::write;
use crate::mod_settings::xml::Kind;
use crate::mod_settings::{
    Filter, Flat, Item, Listed, Shown, Source, Status, editable, listed, of_selected, on_show,
    shown, shown_doc,
};
use crate::{tr, tr_n};

use super::atlas::{self, Tone};
use super::{act, lucide};

/// A line of the index, and a line of the editor's rows (the XML's lines are smaller).
const ROW: f32 = 56.0;
const SETTING: f32 = 48.0;
/// What the mod's own explanation (two lines) adds to a line.
const EXPLAINED: f32 = 30.0;
/// The editor column's widest, and a value field's width.
const COLUMN: f32 = 760.0;
const FIELD: f32 = 180.0;
/// The index beside the editor, and its height when the window is too narrow for it beside.
const LIST: f32 = 320.0;
const LIST_STACKED: f32 = 280.0;
/// A line of XML, and the height of the box it scrolls in.
const LINE: f32 = 18.0;
const XML: f32 = 360.0;
/// A longer line is cut: nobody reads past this in a panel.
const LINE_CHARS: usize = 400;
/// The changes a save would write, listed by name before "and N more".
const MOST_CHANGES: usize = 6;

fn size(bytes: u64) -> String {
    crate::textures::bytes_said(bytes)
}

fn when(modified: u64) -> String {
    match modified {
        0 => tr("Unknown date").into(),
        at => crate::launches::relative(at, crate::launches::now()),
    }
}

fn note(key: &str, says: String, k: &Kit) -> El {
    text(says)
        .key(key)
        .font(k.ty.small)
        .color(atlas::t().sub)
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
        .variant(IconButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .label(tr("Read again"))
        .disabled(s.mod_settings.is_scanning())
        .on_press(|s: &mut App| act(s, Action::ModSettingsScan))
        .build(k)
        .key("mod-settings-read")
        .help(tr("Read the settings folder again, after playing"))
}

fn folder_button(s: &App, key: &'static str, k: &Kit) -> El {
    Button::new(tr("Open config folder"))
        .icon(&lucide::FOLDER)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .disabled(!real(s))
        .on_press(|s: &mut App| act(s, Action::ModSettingsOpenFolder))
        .build(k)
        .key(key)
        .help(folder_help(s, "Open the folder the game keeps settings in"))
}

/// For a file whose mod isn't installed: moves it out of Config, after a question.
fn aside_button(s: &App, key: String, file: String, k: &Kit) -> El {
    Button::new(tr("Set aside…"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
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
        .variant(IconButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .label(tr("Copy path"))
        .disabled(!real(s))
        .on_press(move |s: &mut App| act(s, Action::ModSettingsCopyPath { file: file.clone() }))
        .build(k)
        .key(key)
        .help(folder_help(s, "Copy path"))
}

pub fn body(s: &App, k: &Kit) -> El {
    let page = atlas::page("mod-settings");
    match &s.mod_settings.read {
        None => {
            return page.child(
                atlas::loading("mod-settings-empty", tr("Reading mod settings…")).grow(1.0),
            );
        }
        Some(Err(failed)) => {
            return page.child(
                atlas::failure(
                    "mod-settings-empty",
                    failed.said(),
                    tr("Nothing was changed. Read the folder again once the game has finished writing."),
                    Some(read_button(s, k)),
                )
                .grow(1.0),
            );
        }
        Some(Ok(files)) if files.is_empty() => {
            return page.child(
                atlas::empty(
                    "mod-settings-empty",
                    &lucide::WRENCH,
                    tr("No mod has saved settings yet"),
                    tr("The game makes a mod's file the first time you change its options in game."),
                    Some(
                        row()
                            .gap(8.0)
                            .center_y()
                            .child(read_button(s, k))
                            .child(folder_button(s, "mod-settings-folder", k)),
                    ),
                )
                .grow(1.0),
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
    // A modpack: the load order, where its mods come from, and these settings files.
    let export = Button::new(tr("Export"))
        .icon(&lucide::DOWNLOAD)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .on_press(|s: &mut App| act(s, Action::ModpackExportAsk))
        .build(k)
        .key("mod-settings-export")
        .help(tr(
            "Make a modpack of the load order with its settings files",
        ));
    let import = Button::new(tr("Import"))
        .icon(&lucide::UPLOAD)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .on_press_tx(|s: &mut App, tx: &mut rune::Tx| super::modpack::pick(s, tx))
        .build(k)
        .key("mod-settings-import")
        .help(tr("Open a modpack: its list and its settings files"));
    let header = atlas::header(
        s,
        "mod-settings",
        tr("Mod config"),
        None,
        vec![
            export,
            import,
            folder_button(s, "mod-settings-folder", k),
            read_button(s, k),
        ],
    );
    let toolbar = row()
        .key("mod-settings-bar")
        .w_full()
        .px(atlas::gutter(s))
        .pb(10.0)
        .gap(12.0)
        .center_y()
        .flex_wrap()
        .child(
            atlas::meta(summary)
                .key("mod-settings-summary")
                .min_w(0.0)
                .shrink(),
        );
    let banner = s.live.running.then(|| {
        row()
            .key("mod-settings-running")
            .w_full()
            .px(atlas::gutter(s))
            .py(8.0)
            .fill(atlas::t().warn.alpha(0.12))
            .child(atlas::status(
                "mod-settings-running-said",
                Tone::Warning,
                tr("RimWorld is running: settings are read-only until it closes"),
            ))
    });
    let narrow = atlas::narrow(s);
    let split = match narrow {
        true => col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(side(s, k, true))
            .child(pane(s, k, true)),
        false => row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(side(s, k, false))
            .child(pane(s, k, false)),
    };
    page.child(header)
        .child(toolbar)
        .children(banner)
        .child(split)
}

/// The index: search, the filters, then the files grouped by state.
fn side(s: &App, k: &Kit, narrow: bool) -> El {
    let frame = col()
        .key("mod-settings-side")
        .role("region")
        .label(tr("Mod config files"))
        .min_w(0.0)
        .min_h(0.0);
    let frame = match narrow {
        true => frame
            .w_full()
            .h(LIST_STACKED)
            .border_sides([0.0, 0.0, 1.0, 0.0], atlas::t().line),
        false => frame
            .w(LIST)
            .shrink()
            .h_full()
            .border_sides([0.0, 1.0, 0.0, 0.0], atlas::t().line),
    };
    frame
        .child(search(s, k))
        .child(filters(s))
        .child(list(s, k))
}

fn search(s: &App, k: &Kit) -> El {
    let mut input = TextInput::new(&s.mod_settings.search)
        .placeholder(tr("Search mod config"))
        .label(tr("Search mod config"))
        .leading_icon(&lucide::SEARCH)
        .width(None)
        .height(atlas::control_height())
        .on_edit(|s: &mut App| &mut s.mod_settings.search)
        .on_change(|s: &mut App, _: &mut Tx| {
            let text = s.mod_settings.search.text.clone();
            act(s, Action::ModSettingsSearch { text });
        });
    if !s.mod_settings.search.text.is_empty() {
        // Rune only draws the ×; emptying the box is ours to do.
        input = input.clear_button().on_action(|s: &mut App, _: &mut Tx| {
            act(
                s,
                Action::ModSettingsSearch {
                    text: String::new(),
                },
            )
        });
    }
    row().w_full().px(12.0).pt(12.0).pb(8.0).child(
        input
            .build(k)
            .key("mod-settings-search")
            .label(tr("Search mod config")),
    )
}

fn filters(s: &App) -> El {
    let counts = {
        let all = &listed(s).all;
        Filter::ALL.map(|f| all.iter().filter(|l| f.takes(l.status)).count())
    };
    Filter::ALL.into_iter().zip(counts).fold(
        row()
            .key("mod-settings-filters")
            .role("tablist")
            .label(tr("Which files to list"))
            .w_full()
            .px(12.0)
            .pb(8.0)
            .gap(6.0)
            .flex_wrap()
            .border_sides([0.0, 0.0, 1.0, 0.0], atlas::t().line),
        |pills, (f, n)| pills.child(filter_chip(s, f, n)),
    )
}

fn filter_chip(s: &App, f: Filter, n: usize) -> El {
    let on = s.mod_settings.filter == f;
    atlas::chip(
        &format!("mod-settings-filter-{}", f.key()),
        format!("{} {}", tr(f.label()), n),
        on,
    )
    .on_press(move |s: &mut App| act(s, Action::ModSettingsFilter { show: f }))
}

fn group_name(status: Status) -> String {
    match status {
        Status::Active => tr("Active"),
        Status::Off => tr("Off"),
        Status::NotInstalled => tr("Not installed"),
    }
    .into()
}

fn list(s: &App, k: &Kit) -> El {
    let n = listed(s).items.len();
    if n == 0 {
        let says = match s.mod_settings.search.text.trim().is_empty() {
            true => tr("Nothing to list here"),
            false => tr("No settings file matches that"),
        };
        return col()
            .key("mod-settings-none")
            .w_full()
            .grow(1.0)
            .center()
            .padding(16.0)
            .child(text(says).font(k.ty.ui).color(atlas::t().sub).wrap());
    }
    let kit = k.clone();
    let item = |s: &App, i: usize| listed(s).items.get(i).copied();
    let rows = col()
        .key("mod-settings-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((
            s.mod_settings.revision,
            s.mods.revision(),
            s.mod_settings.open.clone(),
            s.mod_settings.edit.as_ref().map(|e| e.file.clone()),
            s.settings.prefs.language.as_deref(),
        ))
        .virtual_rows(
            n,
            ROW,
            move |s: &App, i| {
                Cow::Owned(match item(s, i) {
                    Some(Item::Heading(status, _)) => format!("mod-settings-group-{status:?}"),
                    Some(Item::File(at)) => {
                        let cache = listed(s);
                        let name = &s.mod_settings.files()[cache.all[at].at].name;
                        format!("mod-settings-file-{name}")
                    }
                    Some(Item::Reset(at)) => {
                        format!("mod-settings-reset-{}", listed(s).reset[at].file)
                    }
                    None => format!("mod-settings-item-{i}"),
                })
            },
            move |s: &App, i| match item(s, i) {
                Some(Item::Heading(status, n)) => heading_row(status, n, &kit),
                Some(Item::File(at)) => {
                    let l = listed(s).all[at].clone();
                    file_row(s, &l)
                }
                Some(Item::Reset(at)) => {
                    let r = listed(s).reset[at].clone();
                    reset_row(&r)
                }
                None => el().h(ROW),
            },
        );
    col()
        .key("mod-settings-list")
        .role("list")
        .label(tr("Mod config"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(rows)
        .scroll_bar(k)
}

fn heading_row(status: Status, n: usize, k: &Kit) -> El {
    row()
        .key(format!("mod-settings-group-{status:?}"))
        .w_full()
        .h(ROW)
        .px(12.0)
        .pb(6.0)
        .gap(8.0)
        .items_end()
        .child(atlas::label(group_name(status)))
        .child(text(n.to_string()).font(k.ty.small).color(atlas::t().faint))
}

fn file_row(s: &App, l: &Listed) -> El {
    let file = &s.mod_settings.files()[l.at];
    let name = file.name.clone();
    let open = s.mod_settings.open.as_deref() == Some(name.as_str());
    let unsaved = s.mod_settings.edit.as_ref().is_some_and(|e| e.file == name);
    let label = match l.status {
        Status::Active => tr!("{}: {}", l.name, l.class),
        Status::Off => tr!("{}: {}, off", l.name, l.class),
        Status::NotInstalled => tr!("{}: {}, not installed", l.name, l.class),
    };
    let about = format!(
        "{} · {} · {}",
        l.class,
        size(file.bytes),
        when(file.modified)
    );
    atlas::item(&format!("mod-settings-file-{name}"), label, open)
        .py(4.0)
        .child(atlas::item_text(l.name.clone(), about))
        .children(unsaved.then(|| {
            atlas::pill(
                &format!("mod-settings-unsaved-{name}"),
                Tone::Warning,
                tr("Unsaved"),
            )
        }))
        .on_press(move |s: &mut App| act(s, Action::ModSettingsOpen { file: name.clone() }))
}

/// An active mod's file that was there at the last scan and isn't now.
fn reset_row(r: &crate::mod_settings::Reset) -> El {
    let says = tr("Settings file gone: may have been reset");
    // A note, not a control: there is no file to open.
    row()
        .key(format!("mod-settings-reset-{}", r.file))
        .role("listitem")
        .label(tr!("{}: {}. {}", r.name, r.class, says))
        .w_full()
        .min_w(0.0)
        .px(12.0)
        .py(4.0)
        .gap(12.0)
        .center_y()
        .child(atlas::item_text(r.name.clone(), says))
        .child(atlas::pill(
            &format!("mod-settings-reset-badge-{}", r.file),
            Tone::Warning,
            tr("Reset?"),
        ))
        .help(says)
}

/// The right side: the open file's editor, or what to do to see one.
fn pane(s: &App, k: &Kit, narrow: bool) -> El {
    let wrap = col()
        .key("mod-settings-pane")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0);
    let wrap = match narrow {
        true => wrap,
        false => wrap.h_full(),
    };
    let named = s
        .mod_settings
        .open
        .as_ref()
        .filter(|open| s.mod_settings.files().iter().any(|f| &f.name == *open));
    match named {
        Some(file) => wrap.child(editor(s, file, "mod-settings-editor", None, k)),
        None => wrap.child(
            atlas::empty(
                "mod-settings-pick",
                &lucide::WRENCH,
                tr("Pick a settings file"),
                tr("Select a file to view its settings. Only active mods can be edited."),
                None,
            )
            .grow(1.0),
        ),
    }
}

/// One change a save would write: the setting, what the file holds now, and what it held when
/// it was read.
struct Change {
    label: String,
    was: String,
    now: String,
}

fn changes_of(s: &App, file: &str) -> Vec<Change> {
    let Some(edit) = s.mod_settings.edit.as_ref().filter(|e| e.file == file) else {
        return Vec::new();
    };
    shown(s, file)
        .map(|sh| {
            sh.rows
                .iter()
                .filter(|f| f.changed && !f.row.heading)
                .map(|f| Change {
                    label: f.row.label.clone(),
                    was: edit
                        .base
                        .find(&f.row.path)
                        .map_or_else(|| tr("(none)").to_string(), |n| n.value.clone()),
                    now: f.row.value.clone(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What Save would write, before it's written: each change, and where the file's backup goes.
fn review(s: &App, file: &str, p: &str, k: &Kit) -> El {
    let t = atlas::t();
    let changes = changes_of(s, file);
    let total = changes.len();
    let mut list = col()
        .key(format!("{p}-diff"))
        .role("list")
        .label(tr("Changes to save"))
        .w_full()
        .gap(4.0);
    for change in changes.iter().take(MOST_CHANGES) {
        list = list.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(change.label.clone())
                        .font(k.ty.small_medium)
                        .color(t.ink)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                )
                .child(el().grow(1.0))
                .child(
                    text(format!("{} → {}", change.was, change.now))
                        .font(k.ty.mono)
                        .color(t.sub)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                ),
        );
    }
    let kept = tr!(
        "Before writing, the file's current bytes are kept in RimHub's backups (kept {} days, up to {} MB). History can put them back.",
        write::KEEP_SECS / 86_400,
        write::KEEP_BYTES / (1024 * 1024)
    );
    let backups = s
        .mod_settings
        .own
        .as_ref()
        .map(|own| tr!("Backups go to {}", write::backups_in(own).display()));
    list.children(
        (total > MOST_CHANGES).then(|| atlas::meta(tr!("and {} more", total - MOST_CHANGES))),
    )
    .child(atlas::meta(kept).key(format!("{p}-backup")))
    .children(backups.map(|said| atlas::meta(said).key(format!("{p}-backup-path")).min_w(0.0)))
}

/// One file's settings with their controls: a header with Save and Discard, then a line to
/// each setting. `p` names the keys, `height` is a fixed height when it isn't in a panel (the
/// Details view), and `None` is the screen's own, which also lists what a save would write.
fn editor(s: &App, file: &str, p: &str, height: Option<f32>, k: &Kit) -> El {
    let Some(at) = s.mod_settings.files().iter().position(|f| f.name == file) else {
        return note(
            "mod-settings-editor-note",
            tr("That settings file is gone").into(),
            k,
        );
    };
    let l = listed(s).all[at].clone();
    let f = &s.mod_settings.files()[at];
    let can = editable(s, at);
    let changes = s
        .mod_settings
        .edit
        .as_ref()
        .filter(|e| e.file == file)
        .map_or(0, |e| e.current.changes_from(&e.base));
    let title = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(l.name.clone())
                .key(format!("{p}-title"))
                .font(k.ty.ui_medium)
                .color(atlas::t().ink)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(l.class.clone())
                .font(k.ty.small)
                .color(atlas::t().faint)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            Button::new(match s.mod_settings.raw {
                true => tr("Config"),
                false => tr("XML"),
            })
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press(|s: &mut App| act(s, Action::ModSettingsRawToggle))
            .build(k)
            .key(format!("{p}-raw"))
            .help(tr("Show the file's XML, read-only, or the settings again")),
        );
    let name = f.name.clone();
    let meta = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(
            text(format!(
                "{} · {} · {}",
                f.name,
                size(f.bytes),
                when(f.modified)
            ))
            .font(k.ty.small)
            .color(atlas::t().faint)
            .shrink()
            .min_w(0.0)
            .truncate(),
        )
        .child(copy_button(
            s,
            format!("mod-settings-copy-{name}"),
            name.clone(),
            k,
        ))
        .children(
            (l.status == Status::NotInstalled)
                .then(|| aside_button(s, format!("mod-settings-aside-{name}"), name.clone(), k)),
        );
    let saving = s.mod_settings.writing.is_some();
    let dirty = (changes > 0).then(|| {
        row()
            .key(format!("{p}-dirty"))
            .w_full()
            .gap(8.0)
            .center_y()
            .px(10.0)
            .py(6.0)
            .radius(8.0)
            .fill(atlas::t().raised)
            .border_sides([0.0, 0.0, 0.0, 2.0], atlas::t().warn)
            .child(atlas::status(
                &format!("{p}-dirty-said"),
                Tone::Warning,
                tr_n!(changes, "{} unsaved change", "{} unsaved changes"),
            ))
            .child(el().grow(1.0))
            .child(
                Button::new(tr("Discard"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Large)
                    .disabled(saving)
                    .on_press(|s: &mut App| act(s, Action::ModSettingsDiscard))
                    .build(k)
                    .key(format!("{p}-discard")),
            )
            .child(
                Button::new(tr("Save"))
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Large)
                    .disabled(saving || can.is_err())
                    .on_press(|s: &mut App| act(s, Action::ModSettingsSave))
                    .build(k)
                    .key(format!("{p}-save")),
            )
    });
    let reason = can
        .as_ref()
        .err()
        .filter(|_| !s.live.running)
        .map(|why| note(&format!("{p}-reason"), why.clone(), k));
    let worded = !s.mod_settings.raw && shown(s, file).is_some_and(|sh| worded(s, file, &sh));
    let from_default = (!s.mod_settings.raw)
        .then(|| shown(s, file))
        .flatten()
        .filter(|sh| sh.known)
        .map(|sh| default_line(s, p, sh.differing, k));
    let head = col()
        .w_full()
        .gap(6.0)
        .px(12.0)
        .py(8.0)
        .child(title)
        .child(meta)
        .children(worded.then(|| {
            note(
                &format!("{p}-labels-note"),
                tr("Labels from the mod's own text").into(),
                k,
            )
        }))
        .children(dirty)
        .children((height.is_none() && changes > 0).then(|| review(s, file, p, k)))
        .children(from_default)
        .children(reason);
    let out = col()
        .key(p.to_owned())
        .w_full()
        .max_w(COLUMN)
        .min_h(0.0)
        .child(head)
        .child(editor_body(s, file, p, can.is_ok(), k));
    match height {
        Some(h) => out.h(h),
        None => out.h_full(),
    }
}

/// How many settings differ from their defaults, and the filter to list only those.
fn default_line(s: &App, p: &str, differing: usize, k: &Kit) -> El {
    let on = s.mod_settings.only_changed;
    row()
        .key(format!("{p}-from-default"))
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(tr_n!(
                differing,
                "{} setting changed from default",
                "{} settings changed from default"
            ))
            .key(format!("{p}-from-default-count"))
            .font(k.ty.small)
            .color(atlas::t().sub)
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
        )
        .child(super::leading_switch(
            &format!("{p}-only-changed"),
            on,
            tr("Show only changed"),
            k,
            move |s| act(s, Action::ModSettingsOnlyChanged { on: !on }),
        ))
}

fn editor_body(s: &App, file: &str, p: &str, can: bool, k: &Kit) -> El {
    let says = |text: String| note(&format!("{p}-problem"), text, k);
    // A file that can't be read or isn't XML the editor can follow: its text, with the reason.
    let doc = shown_doc(s, file);
    let view = s.mod_settings.view.as_ref().filter(|v| v.file == file);
    if view.is_none() && doc.is_err() {
        return col().w_full().px(12.0).child(says(tr("Reading…").into()));
    }
    let problem = doc.as_ref().err().map(|why| match view.map(|v| &v.text) {
        Some(Err(Problem::TooLarge)) => tr!("Too large to show (over {})", size(MOST_BYTES)),
        Some(Err(Problem::Unreadable(why))) => tr!("This file can't be read: {}", why),
        _ => tr!("Shown as XML only: {}", why),
    });
    if let Some(problem) = problem {
        let lines = view.is_some_and(|v| v.text.is_ok());
        return col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(6.0)
            .px(12.0)
            .child(says(problem))
            .children(lines.then(|| raw_lines(s, file, p, k)));
    }
    match s.mod_settings.raw {
        true => raw_lines(s, file, p, k),
        false => setting_rows(s, file, p, can, k),
    }
}

/// The file's text, a line to a row, read-only.
fn raw_lines(s: &App, file: &str, p: &str, k: &Kit) -> El {
    let count = shown(s, file)
        .map(|sh| sh.lines.len())
        .or_else(|| {
            s.mod_settings
                .view
                .as_ref()
                .and_then(|v| v.text.as_ref().ok().map(Vec::len))
        })
        .unwrap_or(0);
    let name = file.to_owned();
    let kit = k.clone();
    let rows = col()
        .key(format!("{p}-lines"))
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((s.mod_settings.edit_rev, file.to_owned()))
        .virtual_rows(
            count,
            LINE,
            {
                let p = p.to_owned();
                move |_: &App, i| Cow::Owned(format!("{p}-line-{i}"))
            },
            move |s: &App, i| {
                let line = shown(s, &name)
                    .and_then(|sh| sh.lines.get(i).cloned())
                    .or_else(|| {
                        s.mod_settings
                            .view
                            .as_ref()
                            .and_then(|v| v.text.as_ref().ok()?.get(i).cloned())
                    })
                    .map_or(String::new(), |l| l.chars().take(LINE_CHARS).collect());
                row().w_full().h(LINE).px(8.0).center_y().child(
                    text(line)
                        .font(kit.ty.mono)
                        .color(atlas::t().ink)
                        .shrink()
                        .truncate(),
                )
            },
        );
    col()
        .key(format!("{p}-xml"))
        .role("document")
        .label(tr("Settings file, read-only"))
        .focusable(true)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .py(6.0)
        .radius(8.0)
        .fill(atlas::t().nav)
        .border(1.0, atlas::t().line)
        .scroll(ScrollSpec::default())
        .child(rows)
        .scroll_bar(k)
}

fn setting_rows(s: &App, file: &str, p: &str, can: bool, k: &Kit) -> El {
    let Some(sh) = shown(s, file) else {
        return note(&format!("{p}-problem"), tr("Reading…").into(), k);
    };
    if sh.rows.is_empty() {
        let says = match sh.known {
            true => tr("No setting differs from its default"),
            false => tr("This file holds no settings"),
        };
        return col().w_full().px(12.0).py(6.0).child(note(
            &format!("{p}-problem"),
            says.into(),
            k,
        ));
    }
    let (name, key, kit) = (file.to_owned(), p.to_owned(), k.clone());
    let wording = worded(s, file, &sh);
    let stacked = stacked(s);
    let line = line_height(s, file, &sh, stacked);
    let rows = col()
        .key(format!("{p}-rows"))
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version((
            s.mod_settings.edit_rev,
            file.to_owned(),
            can,
            s.mod_settings.field.clone(),
            s.mod_settings.field_error.clone(),
            s.settings.prefs.language.as_deref(),
            s.mod_settings.labels.rev,
            s.mod_settings.defaults.rev,
            s.mod_settings.only_changed,
            stacked,
        ))
        .virtual_rows(
            sh.rows.len(),
            line,
            {
                let key = key.clone();
                let name = name.clone();
                move |s: &App, i| {
                    let path = shown(s, &name)
                        .and_then(|sh| sh.rows.get(i).map(|f| f.row.path.clone()))
                        .unwrap_or_default();
                    Cow::Owned(format!("{key}-row-{path}"))
                }
            },
            move |s: &App, i| match shown(s, &name).and_then(|sh| sh.rows.get(i).cloned()) {
                Some(flat) => setting_row(
                    s,
                    &name,
                    &key,
                    &flat,
                    Look {
                        can,
                        wording,
                        stacked,
                        line,
                    },
                    &kit,
                ),
                None => el().h(line),
            },
        );
    col()
        .key(format!("{p}-settings"))
        .role("list")
        .label(tr("Config"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .on_layout(|s: &mut App, rect: [f32; 4]| {
            if (s.mod_settings.rows_w - rect[2]).abs() > 0.5 {
                s.mod_settings.rows_w = rect[2];
            }
        })
        .scroll(ScrollSpec::default())
        .child(rows)
        .scroll_bar(k)
}

/// Whether any of the file's settings found its wording in the mod's own text.
fn worded(s: &App, file: &str, sh: &Shown) -> bool {
    s.mod_settings
        .labels
        .any(file, sh.rows.iter().map(|f| f.row.raw.as_str()))
}

/// Rows make room for an explanation when the mod has any.
fn line_height(s: &App, file: &str, sh: &Shown, stacked: bool) -> f32 {
    let (wording, known) = (worded(s, file, sh), sh.known);
    if stacked {
        // Name and key, the control under them, and the explanation (two lines) and default
        // between when there are any.
        return STACKED + if wording { 32.0 } else { 0.0 } + if known { 24.0 } else { 0.0 };
    }
    SETTING + if wording { EXPLAINED } else { 0.0 }
}

/// Below this width (the name, Changed, Reset and a 180 px field need about 450) the control goes under the setting's name instead of beside it.
const STACK_BELOW: f32 = 460.0;
/// A stacked line: name, key, and a 28 px control under them.
const STACKED: f32 = 84.0;

/// Whether the list is too narrow to hold a name and a control side by side.
fn stacked(s: &App) -> bool {
    let w = s.mod_settings.rows_w;
    w > 0.0 && w < STACK_BELOW
}

/// How a setting's line is laid out, the same for every line of the list.
#[derive(Clone, Copy)]
struct Look {
    can: bool,
    wording: bool,
    stacked: bool,
    line: f32,
}

/// A muted pill, the mark of a setting whose saved value isn't its default.
fn changed_pill(key: String, k: &Kit) -> El {
    row()
        .key(key)
        .h(20.0)
        .px(8.0)
        .center()
        .radius(10.0)
        .border(1.0, k.c.border_base)
        .child(text(tr("Changed")).font(k.ty.small).color(atlas::t().sub))
}

fn setting_row(s: &App, file: &str, p: &str, flat: &Flat, look: Look, k: &Kit) -> El {
    let Look {
        can,
        wording,
        line: line_h,
        ..
    } = look;
    let r = &flat.row;
    // Stacked: the name and its buttons on top, the explanation and default at the line's full
    // width under them, the control last. Headings keep their single line.
    let stack = look.stacked && !r.heading;
    let found = s.mod_settings.labels.of(file, &r.raw);
    let label = found
        .as_ref()
        .map_or_else(|| r.label.clone(), |f| f.label.clone());
    let tip = found.and_then(|f| f.tip);
    let dot = match flat.changed {
        true => el()
            .key(format!("{p}-changed-{}", r.path))
            .size(6.0, 6.0)
            .radius(3.0)
            .fill(k.c.text_accent),
        false => el().size(6.0, 6.0),
    };
    let wrong = s
        .mod_settings
        .field
        .as_deref()
        .filter(|f| *f == r.path)
        .and(s.mod_settings.field_error.clone());
    // The key as the file has it; a list's "li" and a dictionary's "key" say nothing, so those
    // lines are left out (the label is "Item 3" or the dictionary's own key).
    let second = match &wrong {
        Some(why) => Some(
            text(why.clone())
                .key(format!("{p}-error-{}", r.path))
                .font(k.ty.small)
                .color(atlas::t().error)
                .truncate(),
        ),
        None if matches!(r.raw.as_str(), "li" | "key") => None,
        None => Some(
            text(r.raw.clone())
                .font(k.ty.small)
                .color(atlas::t().faint)
                .truncate(),
        ),
    };
    // Room for the mod's own wording of the setting, when something fills it.
    let explain = wording.then(|| {
        text(tip.clone().unwrap_or_default())
            .key(format!("{p}-explain-{}", r.path))
            .font(k.ty.small)
            .color(atlas::t().sub)
            .w_full()
            .wrap()
            .max_lines(2)
    });
    let default = flat.default.as_ref().map(|d| {
        text(tr!("Default: {}", d.said))
            .key(format!("{p}-default-{}", r.path))
            .font(k.ty.small)
            .color(atlas::t().faint)
            .truncate()
    });
    let beside = can && r.removable && r.heading;
    let names = if beside {
        col().w(90.0)
    } else {
        col().grow(1.0)
    }
    .min_w(0.0)
    .gap(1.0)
    .child({
        let name = text(label.clone())
            .font(k.ty.small_medium)
            .color(atlas::t().ink)
            .w_full()
            .truncate();
        match &tip {
            Some(tip) => name.help(tip.clone()),
            None => name,
        }
    });
    let (names, below, default) = if stack {
        (
            names.children(second.map(El::w_full)),
            col().w_full().gap(1.0).children(explain),
            default,
        )
    } else {
        // The default shares the key's line, which keeps a list's many lines close together.
        let keyed = (second.is_some() || default.is_some()).then(|| {
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .children(second.map(|t| t.shrink().min_w(0.0)))
                .child(el().grow(1.0))
                .children(default)
        });
        (names.children(keyed).children(explain), col(), None)
    };
    let frame = if stack {
        col().py(6.0).gap(4.0)
    } else {
        row().gap(8.0).center_y()
    }
    .key(format!("{p}-row-{}", r.path))
    .role("listitem")
    .label(label.clone())
    .w_full()
    .h(line_h)
    .pl(12.0 + 16.0 * r.depth as f32)
    .pr(12.0)
    .border_sides([0.0, 0.0, 1.0, 0.0], atlas::t().line);
    // Stacked, the name and the buttons are a row of their own on top of the line.
    let leading = !stack && !r.heading && can && r.editable && matches!(r.kind, Kind::Bool);
    let (frame, line) = if stack {
        (
            frame,
            row().w_full().gap(8.0).center_y().child(dot).child(names),
        )
    } else {
        (
            el(),
            frame
                .child(dot)
                .children(
                    leading.then(|| control(s, file, p, flat, can, wrong.is_some(), k, stack)),
                )
                .child(names),
        )
    };
    // A list's entries come and go; the file is only changed by Save, and Discard undoes it.
    let remove = (can && r.removable).then(|| {
        let path = r.path.clone();
        Button::new(tr("Remove"))
            .icon(&lucide::X)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| {
                act(s, Action::ModSettingsRemoveItem { path: path.clone() })
            })
            .build(k)
            .key(format!("{p}-remove-{}", r.path))
            .label(tr!("Remove {}", label))
            .help(tr(
                "Remove this item; Save keeps it, Discard brings it back",
            ))
    });
    if r.heading {
        let says = match r.kind {
            Kind::Group => String::new(),
            _ => tr_n!(r.count, "{} item", "{} items"),
        };
        let add = (can && r.kind == Kind::List).then(|| {
            let path = r.path.clone();
            IconButton::new(&lucide::PLUS)
                .variant(IconButtonVariant::Neutral)
                .control_size(ControlSize::Large)
                .label(tr!("Add an item to {}", label))
                .on_press(move |s: &mut App| {
                    act(s, Action::ModSettingsAddItem { path: path.clone() })
                })
                .build(k)
                .key(format!("{p}-add-{}", r.path))
                .help(tr("Add an item, a copy of the last one to change"))
        });
        let count = text(says).font(k.ty.small).color(atlas::t().faint);
        // A list's entry keeps Remove beside its name, not at the far edge of the line.
        if remove.is_some() {
            return line
                .children(remove)
                .child(el().grow(1.0))
                .child(count)
                .children(add);
        }
        return line.child(count).children(add);
    }
    let editable = can && r.editable;
    let differs = flat.default.as_ref().filter(|d| d.differs);
    let pill = differs.map(|_| changed_pill(format!("{p}-differs-{}", r.path), k));
    let reset = differs.filter(|_| editable).map(|_| {
        let path = r.path.clone();
        Button::new(tr("Reset"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| {
                act(s, Action::ModSettingsResetField { path: path.clone() })
            })
            .build(k)
            .key(format!("{p}-reset-{}", r.path))
            .help(tr("Set this back to the mod's default; Save keeps it"))
    });
    if leading {
        return line.children(pill).children(reset).children(remove);
    }
    let control = control(s, file, p, flat, can, wrong.is_some(), k, stack);
    if stack {
        // The default, with its Changed pill and Reset beside it, so the name keeps its room.
        let default = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .children(default.map(|d| d.grow(1.0).min_w(0.0)))
            .children(pill)
            .children(reset);
        return frame
            .child(line.children(remove))
            .children(wording.then_some(below))
            .children(flat.default.is_some().then_some(default))
            .child(control);
    }
    line.children(pill)
        .children(reset)
        .child(control)
        .children(remove)
}

#[allow(clippy::too_many_arguments)]
fn control(
    s: &App,
    file: &str,
    p: &str,
    flat: &Flat,
    can: bool,
    bad: bool,
    k: &Kit,
    stack: bool,
) -> El {
    // Stacked under its name, a field takes the whole line.
    let field = match stack {
        true => (s.mod_settings.rows_w - 40.0 - 16.0 * flat.row.depth as f32).max(60.0),
        false => FIELD,
    };
    let r = &flat.row;
    let (file, path) = (file.to_owned(), r.path.clone());
    let key = format!("{p}-set-{}", r.path);
    let editable = can && r.editable;
    match r.kind {
        Kind::Bool if editable => {
            let on = r.value.eq_ignore_ascii_case("true");
            Switch::new(on)
                .label(r.label.clone())
                .hide_label()
                .on_toggle(move |s: &mut App| {
                    let value = if on { "False" } else { "True" }.to_owned();
                    act(
                        s,
                        Action::ModSettingsEdit {
                            file: file.clone(),
                            path: path.clone(),
                            value,
                        },
                    )
                })
                .build(k)
                .key(key)
        }
        _ if s.mod_settings.field.as_deref() == Some(r.path.as_str()) && editable => {
            let (f, pa) = (file.clone(), path.clone());
            TextInput::new(&s.mod_settings.input)
                .label(r.label.clone())
                .width(Some(field))
                .text_style(k.ty.ui)
                .height(28.0)
                .invalid(bad)
                .autofocus()
                .on_edit(|s: &mut App| &mut s.mod_settings.input)
                .on_change(move |s: &mut App, _: &mut Tx| {
                    let value = s.mod_settings.input.text.clone();
                    act(
                        s,
                        Action::ModSettingsEdit {
                            file: f.clone(),
                            path: pa.clone(),
                            value,
                        },
                    );
                })
                .build(k)
                .key(key)
        }
        _ => {
            let shown = match (r.kind, r.value.as_str()) {
                (_, "") => tr("(empty)").to_string(),
                (Kind::Bool, v) if v.eq_ignore_ascii_case("true") => tr("On").to_string(),
                (Kind::Bool, _) => tr("Off").to_string(),
                (_, v) => v.chars().take(80).collect(),
            };
            let value = row()
                .key(key)
                .role("textbox")
                .label(format!("{}: {}", r.label, r.value))
                .w(field)
                .h(28.0)
                .px(8.0)
                .center_y()
                .radius(6.0)
                .border(1.0, atlas::t().line)
                .child(
                    text(shown)
                        .font(k.ty.ui)
                        .color(if editable {
                            atlas::t().ink
                        } else {
                            atlas::t().sub
                        })
                        .w_full()
                        .truncate(),
                );
            match editable {
                true => value
                    .focusable(true)
                    .hover(k.c.hover)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::ModSettingsField {
                                file: file.clone(),
                                path: path.clone(),
                            },
                        )
                    }),
                false => value,
            }
        }
    }
}

/// The pane's editor, for the Details view's Settings tab: the selected mod's file, in its own
/// geometry.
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
    tab.children(several)
        .child(editor(
            s,
            &file.name,
            "details-settings-editor",
            Some(XML),
            k,
        ))
        .child(row().child(folder_button(s, "details-settings-folder", k)))
}
