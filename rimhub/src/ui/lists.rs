//! The Lists page (`design/Atlas.md`, view 3): the current load order first, then the saved
//! lists as whole rows, the modpack drafts, and the transfer and history sections. An export
//! opens its workspace here instead (`super::modpack::workspace`). The logic is in `crate::lists`;
//! this only builds actions.

use crate::language::tr;
use crate::tr;
use rimstack_core::rimworld::id::fold;
use rune::{El, FileDialogOptions, Tx, col, el, icon, row, text};
use rune_kit::{Kit, TextArea, TextInput};

use super::atlas::{self, Kind, Tone};
use super::{act, icons, lucide, reference};
use crate::app::{Action, App};
use crate::lists::{Kept, Origin, Section};

/// A list's name as a key: `lists-item-<this>`.
fn key_of(name: &str) -> String {
    name.trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect()
}

/// Runs a list action and puts any text it exported on the clipboard.
pub fn act_copying(s: &mut App, action: Action, tx: &mut Tx) {
    act(s, action);
    if let Some(text) = s.lists.exported.take() {
        tx.copy(text);
        s.notice = tr!("{}; copied to the clipboard", s.notice);
    }
    if let Some(text) = s.clipboard.take() {
        tx.copy(text);
    }
}

pub fn count(s: &App) -> String {
    let n = s.lists.kept.len();
    crate::tr_n!(n, "{} list", "{} lists")
}

/// The page's line under its title: how many lists, and the load order's size.
fn subtitle(s: &App) -> String {
    let mods = crate::lists::active_ids(s).len();
    format!(
        "{} · {}",
        count(s),
        crate::tr_n!(
            mods,
            "{} mod in the load order",
            "{} mods in the load order"
        )
    )
}

pub fn body(s: &App, k: &Kit) -> El {
    if let Some(draft) = s.modpack.export.as_ref().filter(|d| d.profile.is_none()) {
        return super::modpack::workspace(s, draft, k);
    }
    let section = s.lists.section;
    let tabs = atlas::tabs(
        "lists-sections",
        tr("Lists"),
        vec![
            section_tab(section, Section::Saved, tr("Saved lists")),
            section_tab(section, Section::Transfer, tr("Import / export")),
            section_tab(section, Section::History, tr("History")),
        ],
    );
    let (scroll_key, content) = match section {
        Section::Saved => ("lists-saved-scroll", saved(s, k)),
        Section::Transfer => ("lists-transfer-scroll", transfer(s, k)),
        Section::History => ("lists-history-scroll", history(s, k)),
    };
    atlas::page("lists")
        .child(atlas::header(
            s,
            "lists",
            tr("Lists"),
            Some(subtitle(s)),
            Vec::new(),
        ))
        .child(row().w_full().px(atlas::gutter(s)).pb(8.0).child(tabs))
        .child(atlas::scroll(s, scroll_key).child(content))
}

fn section_tab(current: Section, section: Section, says: &str) -> El {
    let key = match section {
        Section::Saved => "lists-section-saved",
        Section::Transfer => "lists-section-transfer",
        Section::History => "lists-section-history",
    };
    atlas::tab(key, says, current == section)
        .on_press(move |s: &mut App| act(s, Action::ListsSection { section }))
}

/// A quiet text action: a small link-like button.
fn link(key: &str, says: &str, action: Action) -> El {
    atlas::button(key, says, Kind::Quiet, None)
        .on_press_tx(move |s: &mut App, tx: &mut Tx| act_copying(s, action.clone(), tx))
}

fn save(s: &mut App) {
    let name = s.lists.name.text.trim().to_string();
    act(s, Action::ListSave { name });
}

/// Selecting a list shows its differences from the load order, and names it for Save and Load.
fn select(s: &mut App, name: &str) {
    s.lists.chosen = Some(name.to_string());
    s.lists.name = rune::TextEdit::new(name);
    act(
        s,
        Action::ListCompare {
            name: name.to_string(),
            with: None,
        },
    );
}

// ---- Saved ----

/// The page's first group: the load order as it is, with its name, size and whether it matches
/// the list picked. Save keeps it under a name; Snapshot keeps a dated copy.
fn current(s: &App, active: &[String], k: &Kit) -> El {
    let chosen = s.lists.chosen.as_deref().and_then(|c| s.lists.find(c));
    let state = match chosen {
        Some(kept)
            if kept
                .ids
                .iter()
                .map(|id| fold(id))
                .eq(active.iter().cloned()) =>
        {
            atlas::status("lists-state", Tone::Ready, tr!("Same as {}", kept.name))
        }
        Some(kept) => atlas::status(
            "lists-state",
            Tone::Warning,
            tr!("Differs from the saved list {}", kept.name),
        ),
        None => atlas::status("lists-state", Tone::Neutral, tr("Not saved as a list")),
    };
    let typed = s.lists.name.text.trim().to_string();
    let name = TextInput::new(&s.lists.name)
        .placeholder(tr("Name, e.g. Medieval run"))
        .label(tr("List name"))
        .width(None)
        .height(atlas::control_height())
        .on_edit(|s: &mut App| &mut s.lists.name)
        .on_submit(|s: &mut App, _: &mut Tx| save(s))
        .build(k)
        .key("lists-name")
        .min_w(220.0)
        .grow(1.0);
    let save_button = atlas::when(
        atlas::button("lists-save", tr("Save as list"), Kind::Primary, None)
            .help(tr("Keep the load order under this name")),
        !typed.is_empty(),
        save,
    );
    let snapshot = atlas::button("lists-snapshot", tr("Snapshot"), Kind::Secondary, None)
        .on_press(|s: &mut App| act(s, Action::ListSnapshot))
        .help(tr("Keep a dated copy of the current load order"));
    let rename = s.lists.chosen.clone().filter(|c| {
        !typed.is_empty()
            && c != &typed
            && s.lists.find(c).is_some_and(|l| l.from == Origin::RimHub)
    });
    let rename = rename.map(|from| {
        atlas::button(
            "lists-rename",
            tr!("Rename {}", from),
            Kind::Secondary,
            None,
        )
        .on_press(move |s: &mut App| {
            let to = s.lists.name.text.trim().to_string();
            act(
                s,
                Action::ListRename {
                    name: from.clone(),
                    to,
                },
            );
        })
        .help(tr("Rename selected list"))
    });
    let fresh = row()
        .key("lists-new")
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(atlas::meta(tr("Start over with")))
        .child(link(
            "lists-new-game",
            tr("Only the game"),
            Action::ListNew { expansions: false },
        ))
        .child(link(
            "lists-new-expansions",
            tr("The game and its expansions"),
            Action::ListNew { expansions: true },
        ));
    atlas::card("lists-current")
        .child(atlas::label(tr("Current profile")))
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .gap(2.0)
                .child(atlas::heading(
                    "lists-current-name",
                    chosen.map_or_else(|| tr("Load order").to_string(), |kept| kept.name.clone()),
                ))
                .child(atlas::meta(crate::tr_n!(
                    active.len(),
                    "{} mod in the load order",
                    "{} mods in the load order"
                )))
                .child(state),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(name)
                .child(save_button)
                .child(snapshot),
        )
        .children(rename.map(|r| row().child(r)))
        .child(fresh)
}

/// What the last loaded list names that isn't installed: said, never silently dropped.
fn missing(s: &App, k: &Kit) -> Option<El> {
    let gone = &s.lists.missing;
    if gone.is_empty() {
        return None;
    }
    let list = s.lists.chosen.clone().unwrap_or_default();
    let pending = crate::lists::live_pending(s).is_some();
    let t = atlas::t();
    let intro = match pending {
        true => crate::tr_count!(
            gone.len(),
            "{} mod in {} isn't installed yet. Queue it for download and it joins the load order once installed:",
            "{} mods in {} aren't installed yet. Queue them for download and they join the load order once installed:",
            gone.len(),
            list
        ),
        false => crate::tr_count!(
            gone.len(),
            "{} mod in {} is not installed, so it was left out:",
            "{} mods in {} are not installed, so they were left out:",
            gone.len(),
            list
        ),
    };
    Some(
        col()
            .key("lists-missing")
            .role("status")
            .w_full()
            .gap(4.0)
            .padding(12.0)
            .radius(12.0)
            .fill(t.warn.alpha(0.12))
            .border(1.0, t.warn.alpha(0.45))
            .child(
                text(intro)
                    .font(k.ty.small_medium)
                    .color(t.warn)
                    .wrap(),
            )
            .child(
                // The Workshop's names, when its database knows the package IDs.
                text(
                    gone.iter()
                        .map(|id| crate::lists::missing_name(s, id))
                        .collect::<Vec<_>>()
                        .join(", "),
                )
                .font(k.ty.small)
                .color(t.ink)
                .wrap(),
            )
            .children(pending.then(|| {
                row()
                    .gap(8.0)
                    .flex_wrap()
                    .center_y()
                    .child(
                        atlas::button(
                            "lists-pending-queue",
                            tr("Queue for download"),
                            Kind::Secondary,
                            None,
                        )
                        .on_press(|s: &mut App| act(s, Action::ListQueueMissing))
                        .help(tr(
                            "Queue these mods on Downloads; they join the load order once installed",
                        )),
                    )
                    .child(link(
                        "lists-pending-dismiss",
                        tr("Don't queue"),
                        Action::ListPendingDismiss,
                    ))
            })),
    )
}

/// The lists, as whole rows. Selecting one shows its differences from the load order; the
/// selected one also carries its actions, its provenance and its settings.
fn saved(s: &App, k: &Kit) -> El {
    let active = crate::lists::active_ids(s);
    let chosen = s.lists.chosen.clone();
    let compared = s.reference.compare.as_ref().map(|(name, _)| name.clone());
    let mut comparison = reference::comparison(s, k);
    let mut items = col().key("lists-items").w_full().gap(8.0);
    for l in &s.lists.kept {
        let on = chosen
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case(&l.name));
        let shows = on
            && compared
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case(&l.name));
        let inline = if shows { comparison.take() } else { None };
        items = items.child(saved_row(l, on, &active, inline, s, k));
    }
    let empty = s.lists.kept.is_empty().then(|| {
        atlas::empty(
            "lists-empty",
            &lucide::LIST,
            tr("No lists yet"),
            tr("Name the load order above to keep it."),
            None,
        )
    });
    col()
        .w_full()
        .min_w(0.0)
        .gap(28.0)
        .child(current(s, &active, k))
        .children(missing(s, k))
        .child(
            atlas::section("lists-saved", tr("Saved lists"), None)
                .children(reference::reference_row(s, k))
                .child(items)
                .children(empty)
                .children(comparison),
        )
        .child(drafts(s))
}

fn saved_row(l: &Kept, on: bool, active: &[String], inline: Option<El>, s: &App, k: &Kit) -> El {
    let key = key_of(&l.name);
    let n = l.ids.len();
    let matches = l.ids.iter().map(|id| fold(id)).eq(active.iter().cloned());
    let name = l.name.clone();
    let head = atlas::item(&format!("lists-item-{key}"), l.name.clone(), on)
        .on_press(move |s: &mut App| select(s, &name))
        .child(atlas::item_text(
            l.name.clone(),
            crate::tr_n!(n, "{} mod", "{} mods"),
        ))
        .child(el().grow(1.0))
        .children(matches.then(|| {
            atlas::pill(
                &format!("lists-matches-{key}"),
                Tone::Ready,
                tr("Matches the load order"),
            )
        }))
        .children((l.from == Origin::RimStack).then(|| {
            atlas::pill(
                &format!("lists-origin-{key}"),
                Tone::Neutral,
                tr("RimStack"),
            )
        }));
    let mut entry = col()
        .key(format!("lists-entry-{key}"))
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(head);
    if on {
        entry = entry.child(expansion(s, l, &key, inline, k));
    }
    entry
}

/// What the selected list carries: where it came from, what loading it does, its settings, and
/// the differences from the load order under them.
fn expansion(s: &App, l: &Kept, key: &str, inline: Option<El>, k: &Kit) -> El {
    let enabled = s.lists.own.is_some() && !s.modpack.busy();
    let name = l.name.clone();
    let snapshot = l.name.starts_with(tr("Snapshot"));
    let origin = match l.from {
        Origin::RimHub => tr("Kept in RimHub's lists."),
        Origin::RimStack => tr(
            "From RimStack. Loading or saving it keeps a RimHub copy; RimStack's file stays as it is.",
        ),
    };
    let provenance = format!(
        "{}{}",
        if snapshot {
            tr("A snapshot of the load order. ")
        } else {
            ""
        },
        origin
    );
    let load = atlas::button(
        &format!("lists-load-{key}"),
        tr("Load"),
        Kind::Secondary,
        None,
    )
    .on_press({
        let name = name.clone();
        move |s: &mut App| act(s, Action::ListLoad { name: name.clone() })
    })
    .help(tr(
        "Put this list in the load order (undo takes it back; Save writes it)",
    ));
    let add_to_order = atlas::button(
        &format!("lists-add-order-{key}"),
        tr("Add to load order"),
        Kind::Secondary,
        None,
    )
    .on_press({
        let name = name.clone();
        move |s: &mut App| act(s, Action::ListAddToOrder { name: name.clone() })
    })
    .help(tr(
        "Add the mods this list has that aren't active, keeping the mods already in the load order in place",
    ));
    let copy = atlas::icon_button(
        &format!("lists-copy-{key}"),
        &lucide::COPY,
        tr!("Copy {} as text", l.name),
    )
    .on_press_tx({
        let name = name.clone();
        move |s: &mut App, tx: &mut Tx| {
            let name = Some(name.clone());
            act_copying(s, Action::ListExport { name }, tx)
        }
    });
    let delete = (l.from == Origin::RimHub).then(|| {
        let name = name.clone();
        atlas::icon_button(
            &format!("lists-delete-{key}"),
            &lucide::TRASH,
            tr!("Delete {}", l.name),
        )
        .on_press(move |s: &mut App| act(s, Action::ListDelete { name: name.clone() }))
    });
    let actions = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(load)
        .child(add_to_order)
        .child(reference::compare_button(&l.name, key, k))
        .child(copy)
        .children(delete);
    let note = if s.lists.own.is_none() {
        tr("Profile storage is unavailable in this session")
    } else {
        tr("Optional settings for this list and order. Load the list first.")
    };
    let capture_name = name.clone();
    let review_name = name.clone();
    let settings = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(atlas::meta(note).shrink())
        .child(atlas::when(
            atlas::button(
                &format!("lists-profile-capture-{key}"),
                tr("Capture settings"),
                Kind::Secondary,
                None,
            ),
            enabled,
            move |s: &mut App| {
                act(
                    s,
                    Action::ProfileCapture {
                        name: capture_name.clone(),
                    },
                )
            },
        ))
        .child(atlas::when(
            atlas::button(
                &format!("lists-profile-review-{key}"),
                tr("Review settings"),
                Kind::Secondary,
                None,
            ),
            enabled,
            move |s: &mut App| {
                act(
                    s,
                    Action::ProfileReview {
                        name: review_name.clone(),
                    },
                )
            },
        ));
    col()
        .w_full()
        .min_w(0.0)
        .pl(16.0)
        .gap(12.0)
        .child(atlas::meta(provenance))
        .child(atlas::meta(tr(
            "Load replaces the load order; Add to load order keeps what's there. Save writes it. Undo restores the previous order.",
        )))
        .child(actions)
        .child(settings)
        .children(inline)
}

/// The modpack drafts kept in the editor's library, each opening the export workspace on it.
fn drafts(s: &App) -> El {
    let saved = &s.modpack.editor.saved;
    let open = !s.modpack.busy();
    let rows = saved.iter().enumerate().fold(
        col().key("lists-drafts-rows").w_full().gap(8.0),
        |c, (i, d)| {
            let name = d.name.clone();
            let entry = atlas::item(&format!("pack-open-{i}"), d.name.clone(), false)
                .help(tr("Open this draft in the modpack editor"))
                .child(atlas::item_text(d.name.clone(), d.summary()));
            c.child(atlas::when(entry, open, move |s: &mut App| {
                act(s, Action::ModpackDraftOpen { name: name.clone() })
            }))
        },
    );
    let empty = saved.is_empty().then(|| {
        atlas::empty(
            "lists-drafts-empty",
            &lucide::LAYERS,
            tr("No drafts yet"),
            tr("Drafts you save in the modpack editor are kept here to reopen."),
            Some(
                atlas::button(
                    "modpack-open-editor",
                    tr("Open the modpack editor"),
                    Kind::Secondary,
                    None,
                )
                .on_press(|s: &mut App| act(s, Action::ModpackExportAsk)),
            ),
        )
    });
    atlas::section("lists-drafts", tr("Modpack drafts"), None)
        .child(rows)
        .children(empty)
}

// ---- Transfer ----

fn transfer(s: &App, k: &Kit) -> El {
    col()
        .w_full()
        .gap(28.0)
        .child(
            atlas::section("lists-export", tr("Export"), None)
                .child(atlas::meta(tr(
                    "Copy the load order as text, or make a modpack: its mods, settings and drafts.",
                )))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .flex_wrap()
                        .child(
                            atlas::button(
                                "lists-copy-order",
                                tr("Copy the load order as text"),
                                Kind::Secondary,
                                None,
                            )
                            .on_press_tx(|s: &mut App, tx: &mut Tx| {
                                act_copying(s, Action::ListExport { name: None }, tx)
                            }),
                        )
                        .child(
                            atlas::button(
                                "lists-save-file",
                                tr("Save to file…"),
                                Kind::Secondary,
                                None,
                            )
                            .on_press_tx(|s: &mut App, tx: &mut Tx| save_file_dialog(s, tx))
                            .help(tr(
                                "Write the current load order as ModsConfig.xml to a file",
                            )),
                        )
                        .child(
                            atlas::button(
                                "lists-export-modpack",
                                tr("Export modpack…"),
                                Kind::Primary,
                                None,
                            )
                            .on_press(|s: &mut App| act(s, Action::ModpackExportAsk))
                            .help(tr(
                                "Build a pack from the active order or reopen a saved draft",
                            )),
                        )
                        .child(
                            atlas::button(
                                "lists-import-modpack",
                                tr("Import modpack…"),
                                Kind::Secondary,
                                None,
                            )
                            .on_press_tx(|s: &mut App, tx: &mut Tx| super::modpack::pick(s, tx))
                            .help(tr(
                                "Add a modpack's list to Lists and its settings files to the game",
                            )),
                        )
                        .child(
                            link(
                                "lists-share",
                                tr("Share on Rentry.co"),
                                Action::RentryAsk,
                            )
                            .help(tr("Publishes the load order as a public page at Rentry.co")),
                        ),
                ),
        )
        .children(sharing(s))
        .child(import(s, k))
}

/// The question before publishing, and the page once it's made.
fn sharing(s: &App) -> Option<El> {
    let says = |said: String| atlas::meta(said).w_full();
    let card = atlas::card("lists-rentry")
        .role("group")
        .label(tr("Share on Rentry.co"))
        .w_full();
    if s.rentry.asking {
        return Some(
            card.child(says(
                tr("The load order is published at a public link on Rentry.co that anyone who has it can open.")
                    .into(),
            ))
            .child(
                row()
                    .gap(8.0)
                    .flex_wrap()
                    .child(
                        atlas::button("lists-rentry-publish", tr("Publish"), Kind::Secondary, None)
                            .on_press(|s: &mut App| act(s, Action::RentryPublish)),
                    )
                    .child(link(
                        "lists-rentry-cancel",
                        tr("Cancel"),
                        Action::RentryCancel,
                    )),
            ),
        );
    }
    let page = s.rentry.published.as_ref()?;
    Some(
        card.child(says(page.url.clone()))
            .child(says(tr!(
                "Edit code: {} (it isn't kept after this)",
                page.edit_code
            )))
            .child(
                row()
                    .gap(8.0)
                    .flex_wrap()
                    .child(link(
                        "lists-rentry-copy",
                        tr("Copy link"),
                        Action::RentryCopy { code: false },
                    ))
                    .child(link(
                        "lists-rentry-code",
                        tr("Copy edit code"),
                        Action::RentryCopy { code: true },
                    ))
                    .child(link(
                        "lists-rentry-close",
                        tr("Close"),
                        Action::RentryDismiss,
                    )),
            ),
    )
}

fn import(s: &App, k: &Kit) -> El {
    let has_text = !s.lists.paste.text.trim().is_empty();
    let area = TextArea::new(&s.lists.paste)
        .placeholder(tr(
            "Paste a list from RimHub, RimStack or RimSort, or a Rentry.co link",
        ))
        .label(tr("List to import"))
        .width(None)
        .rows(4)
        .on_edit(|s: &mut App| &mut s.lists.paste)
        .build(k)
        .key("lists-paste");
    let paste = atlas::button("lists-paste-clipboard", tr("Paste"), Kind::Secondary, None)
        .on_press_tx(|_: &mut App, tx: &mut Tx| {
            tx.read_clipboard(|s: &mut App, content, _| {
                s.lists.paste = rune::TextEdit::new(content.text());
            })
        })
        .help(tr("Put the clipboard's text in the box"));
    let import = atlas::when(
        atlas::button("lists-import", tr("Import as list"), Kind::Secondary, None).help(tr(
            "Keep the pasted list under the name above (or \"Imported list\")",
        )),
        has_text,
        |s: &mut App| {
            let text = s.lists.paste.text.clone();
            let name = import_name(s);
            act(s, Action::ListImport { name, text });
        },
    );
    col()
        .key("lists-import-box")
        .w_full()
        .gap(8.0)
        .child(atlas::heading("lists-import-heading", tr("Import")))
        .child(
            TextInput::new(&s.lists.import_name)
                .placeholder(tr("Imported list"))
                .label(tr("List name"))
                .width(None)
                .height(atlas::control_height())
                .on_edit(|s: &mut App| &mut s.lists.import_name)
                .build(k)
                .key("lists-import-name")
                .w_full(),
        )
        .child(area)
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(
                    atlas::button(
                        "lists-open-file",
                        tr("Open file…"),
                        Kind::Secondary,
                        None,
                    )
                    .on_press_tx(|s: &mut App, tx: &mut Tx| open_file_dialog(s, tx))
                    .help(tr(
                        "Read a ModsConfig.xml, RimSort list, .rml, save, RimStack list or text file into a list named after the file",
                    )),
                )
                .child(paste)
                .child(import),
        )
}

fn open_file_dialog(_: &mut App, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: tr("Open a mod list").into(),
        ..FileDialogOptions::new()
    }
    .filter(tr("Mod lists"), &["xml", "rml", "json", "txt", "md", "rws"]);
    tx.open_file(options, |s: &mut App, picked, _: &mut Tx| {
        if let Ok(Some(path)) = picked {
            act(
                s,
                Action::ListOpenFile {
                    path: path.display().to_string(),
                },
            );
        }
    });
}

fn save_file_dialog(_: &mut App, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: tr("Save the load order").into(),
        file_name: Some("ModsConfig.xml".into()),
        ..FileDialogOptions::new()
    }
    .filter(tr("ModsConfig.xml"), &["xml"]);
    tx.save_file(options, |s: &mut App, picked, _: &mut Tx| {
        if let Ok(Some(path)) = picked {
            act(
                s,
                Action::ListSaveFile {
                    path: path.display().to_string(),
                    overwrite: false,
                },
            );
        }
    });
}

/// The name typed above, else "Imported list", numbered past any taken.
fn import_name(s: &App) -> String {
    let typed = s.lists.import_name.text.trim();
    if !typed.is_empty() {
        return typed.to_string();
    }
    (1..)
        .map(|n| match n {
            1 => tr("Imported list").to_string(),
            n => tr!("Imported list {}", n),
        })
        .find(|name| s.lists.find(name).is_none())
        .unwrap_or_default()
}

// ---- History ----

/// Earlier load orders shown, newest first; the rest are kept but not listed.
const EARLIER_SHOWN: usize = 6;
/// Journal entries shown, newest first.
const JOURNAL_SHOWN: usize = 20;

fn history(s: &App, k: &Kit) -> El {
    let earlier = earlier(s, k);
    let journal = journal(s, k);
    let empty = earlier.is_none() && journal.is_none();
    col()
        .w_full()
        .gap(28.0)
        .children(earlier)
        .children(journal)
        .children(empty.then(|| {
            atlas::empty(
                "lists-history-empty",
                &lucide::CLOCK,
                tr("No history yet"),
                tr("Changes RimHub makes to your load order and settings are listed here."),
                None,
            )
        }))
}

/// When a row's change was made, with the full date and time on hover.
fn when_said(key: String, at: u64, k: &Kit) -> El {
    text(crate::launches::relative(at, crate::launches::now()))
        .key(key)
        .font(k.ty.small)
        .color(atlas::t().faint)
        .help(crate::launches::moment(at))
}

/// A history row: what, then when, then its one button.
fn history_row(key: String, label: String) -> El {
    row()
        .key(key)
        .role("listitem")
        .label(label)
        .w_full()
        .min_h(atlas::control_height())
        .px(12.0)
        .gap(8.0)
        .radius(8.0)
        .center_y()
        .hover_fill(atlas::t().hover)
}

/// The load orders kept before a save, sort, list or hunt, each with Restore.
fn earlier(s: &App, k: &Kit) -> Option<El> {
    let kept = &s.history.kept.earlier;
    if kept.is_empty() {
        return None;
    }
    let t = atlas::t();
    let rows = kept.iter().rev().take(EARLIER_SHOWN).map(|e| {
        let when = crate::launches::moment(e.at);
        let mods = crate::tr_n!(e.ids.len(), "{} mod", "{} mods");
        let id = e.id;
        let restore = atlas::button(
            &format!("earlier-restore-{id}"),
            tr("Restore"),
            Kind::Secondary,
            None,
        )
        .on_press(move |s: &mut App| act(s, Action::EarlierRestore { id }))
        .label(tr!("Restore the load order from {}", when))
        .help(tr(
            "Put this load order back (undo takes it back; Save writes it)",
        ));
        history_row(
            format!("earlier-{id}"),
            format!("{}, {}, {}", e.why.said(), when, mods),
        )
        .child(
            text(e.why.said())
                .font(k.ty.ui)
                .color(t.ink)
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .child(text(mods).font(k.ty.small).color(t.faint))
        .child(el().grow(1.0))
        .child(when_said(format!("earlier-when-{id}"), e.at, k))
        .child(restore)
    });
    Some(
        col()
            .key("earlier")
            .role("list")
            .label(tr("Load order backups"))
            .w_full()
            .gap(4.0)
            .child(atlas::heading("earlier-heading", tr("Load order backups")))
            .children(rows),
    )
}

/// A journal entry's icon, by the name its writer gave; a clock for any other.
fn glyph(name: &str) -> &'static rune::Icon {
    match name {
        "sort" => &lucide::SORT,
        "save" => &lucide::SAVE,
        "image" => &lucide::IMAGE,
        "download" => &lucide::DOWNLOAD,
        "sliders" => &lucide::WRENCH,
        "list" => &lucide::LIST,
        _ => &lucide::CLOCK,
    }
}

/// What RimHub changed, newest first, each with Take back when its writer can.
fn journal(s: &App, k: &Kit) -> Option<El> {
    let kept = &s.history.kept.journal;
    if kept.is_empty() {
        return None;
    }
    let t = atlas::t();
    let rows = kept.iter().rev().take(JOURNAL_SHOWN).map(|e| {
        let when = crate::launches::moment(e.at);
        let id = e.id;
        let take_back = s.history.takes_back(e).then(|| {
            atlas::button(
                &format!("journal-take-back-{id}"),
                tr("Take back"),
                Kind::Secondary,
                Some(&icons::UNDO),
            )
            .on_press(move |s: &mut App| act(s, Action::HistoryTakeBack { id }))
            .label(tr!("Take back: {}", e.what))
        });
        let taken = e
            .taken_back
            .then(|| text(tr("Taken back")).font(k.ty.small).color(t.faint));
        history_row(format!("journal-{id}"), format!("{}, {}", e.what, when))
            .child(icon(glyph(&e.icon), 14.0).color(t.faint))
            .child(
                text(e.what.clone())
                    .font(k.ty.ui)
                    .color(if e.taken_back { t.faint } else { t.ink })
                    .truncate()
                    .shrink()
                    .min_w(0.0),
            )
            .child(el().grow(1.0))
            .child(when_said(format!("journal-when-{id}"), e.at, k))
            .children(taken)
            .children(take_back)
    });
    Some(
        col()
            .key("journal")
            .role("list")
            .label(tr("Change history"))
            .w_full()
            .gap(4.0)
            .child(atlas::heading("journal-heading", tr("Change history")))
            .children(rows),
    )
}
