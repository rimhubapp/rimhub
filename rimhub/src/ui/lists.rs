//! The Lists panel: keep the load order under a name, load, rename, delete and share lists as
//! text. The logic is in `crate::lists`; this only builds actions.

use crate::language::tr;
use crate::tr;
use rune::{El, Icon, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{
    Badge, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, ScrollBar,
    TextArea, TextInput,
};

use super::{act, icons, lucide};
use crate::app::{Action, App};
use crate::lists::{Kept, Origin};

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

pub fn body(s: &App, k: &Kit) -> El {
    use crate::lists::Section;
    let section = s.lists.section;
    let tabs = rune_kit::SegmentedControl::new(
        &[tr("Saved lists"), tr("Import / export"), tr("History")],
        Some(section as usize),
    )
    .label(tr("Lists"))
    .fit()
    .on_pick(|s: &mut App, i, _: &mut Tx| {
        act(
            s,
            Action::ListsSection {
                section: [Section::Saved, Section::Transfer, Section::History][i],
            },
        )
    })
    .build(k)
    .key("lists-sections");
    let typed = s.lists.name.text.trim().to_string();
    let name = TextInput::new(&s.lists.name)
        .placeholder(tr("Name, e.g. Medieval run"))
        .label(tr("List name"))
        .width(None)
        .on_edit(|s: &mut App| &mut s.lists.name)
        .on_submit(|s: &mut App, _: &mut Tx| save(s))
        .build(k)
        .key("lists-name")
        .grow(1.0)
        .min_w(0.0);
    let save_button = Button::new(tr("Save as list"))
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Small)
        .disabled(typed.is_empty())
        .on_press(save)
        .build(k)
        .key("lists-save")
        .help(tr("Keep the load order under this name"));
    let rename = s.lists.chosen.clone().filter(|c| {
        !typed.is_empty()
            && c != &typed
            && s.lists.find(c).is_some_and(|l| l.from == Origin::RimHub)
    });
    let rename = rename.map(|from| {
        Button::new(tr!("Rename {}", from))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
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
            .build(k)
            .key("lists-rename")
            .help(tr("Rename selected list"))
    });
    let top = col()
        .key("lists-top")
        .w_full()
        .gap(8.0)
        .padding(12.0)
        .border(1.0, k.c.border_weak)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(name)
                .child(save_button),
        )
        .children(rename);
    let transfer = col().w_full().gap(12.0)
        .child(heading(tr("Load order"),k))
        .child(
            row()
                .gap(8.0)
                .w_full().flex_wrap()
                .child(
                    Button::new(tr("Copy the load order as text"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press_tx(|s: &mut App, tx| {
                            act_copying(s, Action::ListExport { name: None }, tx)
                        })
                        .build(k)
                        .key("lists-copy-order"),
                )
                .child(
                    Button::new(tr("Export modpack…"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut App| act(s, Action::ModpackExportAsk))
                        .build(k)
                        .key("lists-export-modpack")
                        .help(tr("A file with the load order, where each mod comes from, and its settings")),
                )
                .child(
                    Button::new(tr("Import modpack…"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press_tx(|s: &mut App, tx| super::modpack::pick(s, tx))
                        .build(k)
                        .key("lists-import-modpack")
                        .help(tr("Add a modpack's list to Lists and its settings files to the game")),
                )
                .child(
                    quiet(
                        "lists-share",
                        tr("Share on Rentry.co"),
                        Action::RentryAsk,
                        k,
                    )
                    .help(tr("Publishes the load order as a public page at Rentry.co")),
                ),
        )
        .children(sharing(s,k))
        .child(import(s,k));
    let saved_tools = col()
        .w_full()
        .gap(10.0)
        .child(fresh(k))
        .children(super::reference::reference_row(s, k));
    let rows = s
        .lists
        .kept
        .iter()
        .fold(col().key("lists-items").w_full().gap(6.0), |c, l| {
            c.child(item(s, l, k))
        });
    let empty = s.lists.kept.is_empty().then(|| {
        text(tr("No lists yet. Name the load order above to keep it."))
            .key("lists-empty")
            .font(k.ty.small)
            .color(k.c.text_faint)
            .wrap()
    });
    let contents = col().w_full().gap(14.0);
    let contents = match section {
        Section::Saved => contents
            .children(missing(s, k))
            .child(rows)
            .children(empty)
            .children(super::reference::comparison(s, k))
            .child(el().w_full().h(1.0).fill(k.c.border_weak))
            .child(saved_tools),
        Section::Transfer => contents.child(transfer),
        Section::History => {
            let earlier = earlier(s, k);
            let journal = journal(s, k);
            let empty = earlier.is_none() && journal.is_none();
            contents
                .children(earlier)
                .children(journal)
                .children(empty.then(|| {
                    text(tr("No history yet"))
                        .font(k.ty.ui)
                        .color(k.c.text_muted)
                }))
        }
    };
    col()
        .key("lists")
        .w_full()
        .min_h(0.0)
        .child(row().w_full().px(12.0).py(10.0).scroll_x().child(tabs))
        .children((section == Section::Saved).then_some(top))
        .child(
            col()
                .key(match section {
                    Section::Saved => "lists-saved-scroll",
                    Section::Transfer => "lists-transfer-scroll",
                    Section::History => "lists-history-scroll",
                })
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(12.0)
                .scroll(ScrollSpec::default())
                .child(contents)
                .scroll_bar(k),
        )
}

fn quiet(key: &str, label: &str, action: Action, k: &Kit) -> El {
    Button::new(label)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .on_press_tx(move |s: &mut App, tx| act_copying(s, action.clone(), tx))
        .build(k)
        .key(key.to_owned())
}

/// Starting over from the game, which one Undo takes back.
fn fresh(k: &Kit) -> El {
    row()
        .key("lists-new")
        .gap(8.0)
        .center_y()
        .w_full()
        .flex_wrap()
        .child(
            text(tr("Start over with"))
                .font(k.ty.small)
                .color(k.c.text_muted),
        )
        .child(quiet(
            "lists-new-game",
            tr("Only the game"),
            Action::ListNew { expansions: false },
            k,
        ))
        .child(quiet(
            "lists-new-expansions",
            tr("The game and its expansions"),
            Action::ListNew { expansions: true },
            k,
        ))
}

/// The question before publishing, and the page once it's made.
fn sharing(s: &App, k: &Kit) -> Option<El> {
    let says = |said: String| {
        text(said)
            .font(k.ty.small)
            .color(k.c.text_base)
            .w_full()
            .wrap()
    };
    let card = col()
        .key("lists-rentry")
        .role("group")
        .label(tr("Share on Rentry.co"))
        .w_full()
        .gap(6.0)
        .padding(10.0)
        .radius(8.0)
        .border(1.0, k.c.border_weak);
    if s.rentry.asking {
        return Some(
            card.child(says(
                tr("The load order is published at a public link on Rentry.co that anyone who has it can open.")
                    .into(),
            ))
            .child(
                row()
                    .gap(8.0)
                    .child(
                        Button::new(tr("Publish"))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press(|s: &mut App| act(s, Action::RentryPublish))
                            .build(k)
                            .key("lists-rentry-publish"),
                    )
                    .child(quiet(
                        "lists-rentry-cancel",
                        tr("Cancel"),
                        Action::RentryCancel,
                        k,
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
                    .wrap()
                    .child(quiet(
                        "lists-rentry-copy",
                        tr("Copy link"),
                        Action::RentryCopy { code: false },
                        k,
                    ))
                    .child(quiet(
                        "lists-rentry-code",
                        tr("Copy edit code"),
                        Action::RentryCopy { code: true },
                        k,
                    ))
                    .child(quiet(
                        "lists-rentry-close",
                        tr("Close"),
                        Action::RentryDismiss,
                        k,
                    )),
            ),
    )
}

fn save(s: &mut App) {
    let name = s.lists.name.text.trim().to_string();
    act(s, Action::ListSave { name });
}

fn item(s: &App, l: &Kept, k: &Kit) -> El {
    let key = key_of(&l.name);
    let chosen = s
        .lists
        .chosen
        .as_deref()
        .is_some_and(|c| c.eq_ignore_ascii_case(&l.name));
    let name = l.name.clone();
    let load = Button::new(tr("Load"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .on_press({
            let name = name.clone();
            move |s: &mut App| act(s, Action::ListLoad { name: name.clone() })
        })
        .build(k)
        .key(format!("lists-load-{key}"))
        .help(tr(
            "Put this list in the load order (undo takes it back; Save writes it)",
        ));
    let copy = IconButton::new(&rune_kit::glyphs::COPY)
        .variant(IconButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .label(tr!("Copy {} as text", l.name))
        .on_press_tx({
            let name = name.clone();
            move |s: &mut App, tx| {
                let name = Some(name.clone());
                act_copying(s, Action::ListExport { name }, tx)
            }
        })
        .build(k)
        .key(format!("lists-copy-{key}"));
    let delete = (l.from == Origin::RimHub).then(|| {
        let name = name.clone();
        IconButton::new(&icons::CLOSE)
            .variant(IconButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .label(tr!("Delete {}", l.name))
            .on_press(move |s: &mut App| act(s, Action::ListDelete { name: name.clone() }))
            .build(k)
            .key(format!("lists-delete-{key}"))
    });
    let n = l.ids.len();
    let mut r = row()
        .key(format!("lists-item-{key}"))
        .role("option")
        .label(l.name.clone())
        .a11y_selected(chosen)
        .w_full()
        .pl(10.0)
        .pr(4.0)
        .py(9.0)
        .border(1.0, k.c.border_weak)
        .fill(k.c.layer_01)
        .gap(8.0)
        .radius(6.0)
        .center_y()
        .hover(k.c.hover)
        .child(
            col()
                .gap(1.0)
                .shrink()
                .min_w(0.0)
                .child(
                    text(l.name.clone())
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .truncate(),
                )
                .child(
                    text(crate::tr_n!(n, "{} mod", "{} mods"))
                        .font(k.ty.small)
                        .color(k.c.text_faint),
                ),
        )
        .child(el().grow(1.0))
        .children((l.from == Origin::RimStack).then(|| Badge::new("RimStack").build(k)))
        .child(load)
        .child(super::reference::compare_button(&l.name, &key, k))
        .child(copy)
        .children(delete)
        .on_press(move |s: &mut App| {
            s.lists.chosen = Some(name.clone());
            s.lists.name = rune::TextEdit::new(name.as_str());
        });
    if chosen {
        r = r.fill(k.c.bg_accent.alpha(0.22));
    }
    r
}

/// What the last loaded list names that isn't installed: said, never silently dropped.
fn missing(s: &App, k: &Kit) -> Option<El> {
    let gone = &s.lists.missing;
    if gone.is_empty() {
        return None;
    }
    let list = s.lists.chosen.clone().unwrap_or_default();
    Some(
        col()
            .key("lists-missing")
            .role("status")
            .w_full()
            .gap(4.0)
            .padding(10.0)
            .radius(8.0)
            .fill(k.c.warning.bg)
            .border(1.0, k.c.warning.border)
            .child(
                text(crate::tr_count!(
                    gone.len(),
                    "{} mod in {} is not installed, so it was left out:",
                    "{} mods in {} are not installed, so they were left out:",
                    gone.len(),
                    list
                ))
                .font(k.ty.small_medium)
                .color(k.c.warning.fg)
                .wrap(),
            )
            .child(
                // The Workshop's names, when its database knows the package IDs.
                text(
                    gone.iter()
                        .map(|id| s.mods.missing_name(id))
                        .collect::<Vec<_>>()
                        .join(", "),
                )
                .font(k.ty.small)
                .color(k.c.text_base)
                .wrap(),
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
    let paste = Button::new(tr("Paste"))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .on_press_tx(|_: &mut App, tx| {
            tx.read_clipboard(|s: &mut App, content, _| {
                s.lists.paste = rune::TextEdit::new(content.text());
            })
        })
        .build(k)
        .key("lists-paste-clipboard")
        .help(tr("Put the clipboard's text in the box"));
    let import = Button::new(tr("Import as list"))
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Small)
        .disabled(!has_text)
        .on_press(|s: &mut App| {
            let text = s.lists.paste.text.clone();
            let name = import_name(s);
            act(s, Action::ListImport { name, text });
        })
        .build(k)
        .key("lists-import")
        .help(tr(
            "Keep the pasted list under the name above (or \"Imported list\")",
        ));
    col()
        .key("lists-import-box")
        .w_full()
        .gap(8.0)
        .child(
            text(tr("Import"))
                .font(k.ty.small_medium)
                .color(k.c.text_muted),
        )
        .child(
            TextInput::new(&s.lists.import_name)
                .placeholder(tr("Imported list"))
                .label(tr("List name"))
                .width(None)
                .on_edit(|s: &mut App| &mut s.lists.import_name)
                .build(k)
                .key("lists-import-name"),
        )
        .child(area)
        .child(row().gap(8.0).child(paste).child(import))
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

/// Earlier load orders shown, newest first; the rest are kept but not listed.
const EARLIER_SHOWN: usize = 6;
/// Journal entries shown, newest first.
const JOURNAL_SHOWN: usize = 20;

fn heading(said: &str, k: &Kit) -> El {
    text(said.to_string())
        .font(k.ty.ui_medium)
        .color(k.c.text_strong)
}

/// When a row's change was made, with the full date and time on hover.
fn when_said(key: String, at: u64, k: &Kit) -> El {
    text(crate::launches::relative(at, crate::launches::now()))
        .key(key)
        .font(k.ty.small)
        .color(k.c.text_faint)
        .help(crate::launches::moment(at))
}

/// A quiet row: what, then when, then its one button.
fn history_row(key: String, label: String, k: &Kit) -> El {
    row()
        .key(key)
        .role("listitem")
        .label(label)
        .w_full()
        .pl(10.0)
        .pr(4.0)
        .py(5.0)
        .gap(8.0)
        .radius(6.0)
        .center_y()
        .hover(k.c.hover)
}

/// The load orders kept before a save, sort, list or hunt, each with Restore.
fn earlier(s: &App, k: &Kit) -> Option<El> {
    let kept = &s.history.kept.earlier;
    if kept.is_empty() {
        return None;
    }
    let rows = kept.iter().rev().take(EARLIER_SHOWN).map(|e| {
        let when = crate::launches::moment(e.at);
        let mods = crate::tr_n!(e.ids.len(), "{} mod", "{} mods");
        let id = e.id;
        let restore = Button::new(tr("Restore"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| act(s, Action::EarlierRestore { id }))
            .build(k)
            .key(format!("earlier-restore-{id}"))
            .label(tr!("Restore the load order from {}", when))
            .help(tr(
                "Put this load order back (undo takes it back; Save writes it)",
            ));
        history_row(
            format!("earlier-{id}"),
            format!("{}, {}, {}", e.why.said(), when, mods),
            k,
        )
        .child(
            text(e.why.said())
                .font(k.ty.ui)
                .color(k.c.text_base)
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .child(text(mods).font(k.ty.small).color(k.c.text_faint))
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
            .gap(2.0)
            .child(heading(tr("Load order backups"), k))
            .children(rows),
    )
}

/// A journal entry's icon, by the name its writer gave; a clock for any other.
fn glyph(name: &str) -> &'static Icon {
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
    let rows = kept.iter().rev().take(JOURNAL_SHOWN).map(|e| {
        let when = crate::launches::moment(e.at);
        let id = e.id;
        let take_back = s.history.takes_back(e).then(|| {
            Button::new(tr("Take back"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| act(s, Action::HistoryTakeBack { id }))
                .build(k)
                .key(format!("journal-take-back-{id}"))
                .label(tr!("Take back: {}", e.what))
        });
        let taken = e.taken_back.then(|| {
            text(tr("Taken back"))
                .font(k.ty.small)
                .color(k.c.text_faint)
        });
        history_row(format!("journal-{id}"), format!("{}, {}", e.what, when), k)
            .child(icon(glyph(&e.icon), 13.0).color(k.c.icon_muted))
            .child(
                text(e.what.clone())
                    .font(k.ty.ui)
                    .color(match e.taken_back {
                        true => k.c.text_faint,
                        false => k.c.text_base,
                    })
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
            .gap(2.0)
            .child(heading(tr("Change history"), k))
            .children(rows),
    )
}
