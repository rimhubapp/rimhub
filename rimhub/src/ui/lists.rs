//! The Lists panel: keep the load order under a name, load, rename, delete and share lists as
//! text. The logic is in `crate::lists`; this only builds actions.

use crate::language::tr;
use crate::tr;
use rune::{El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{
    Badge, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, ScrollBar,
    TextArea, TextInput,
};

use super::{act, icons, plural};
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
    format!("{n} list{}", plural(n))
}

pub fn body(s: &App, k: &Kit) -> El {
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
            .help(tr("Give the picked list the name typed here"))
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
        .child(
            row().gap(8.0).wrap().children(rename).child(
                Button::new(tr("Copy the load order as text"))
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .on_press_tx(|s: &mut App, tx| {
                        act_copying(s, Action::ListExport { name: None }, tx)
                    })
                    .build(k)
                    .key("lists-copy-order"),
            ),
        )
        .children(super::reference::reference_row(s, k));
    let rows = s
        .lists
        .kept
        .iter()
        .fold(col().key("lists-items").w_full().gap(2.0), |c, l| {
            c.child(item(s, l, k))
        });
    let empty = s.lists.kept.is_empty().then(|| {
        text(tr("No lists yet. Name the load order above to keep it."))
            .key("lists-empty")
            .font(k.ty.small)
            .color(k.c.text_faint)
            .wrap()
    });
    col().key("lists").w_full().min_h(0.0).child(top).child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .padding(10.0)
            .gap(12.0)
            .scroll(ScrollSpec::default())
            .children(missing(s, k))
            .child(rows)
            .children(empty)
            .children(super::reference::comparison(s, k))
            .child(el().w_full().h(1.0).fill(k.c.border_weak))
            .child(import(s, k))
            .scroll_bar(k),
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
        .variant(IconButtonVariant::GhostMuted)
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
            .variant(IconButtonVariant::GhostMuted)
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
        .py(4.0)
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
                    text(format!("{n} mod{}", plural(n)))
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
                text(format!(
                    "{} mod{} in {list} {} not installed, so {} left out:",
                    gone.len(),
                    plural(gone.len()),
                    if gone.len() == 1 { "is" } else { "are" },
                    if gone.len() == 1 {
                        "it was"
                    } else {
                        "they were"
                    },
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
        .placeholder(tr("Paste a list from RimHub, RimStack or RimSort here"))
        .label(tr("List to import"))
        .width(None)
        .rows(4)
        .on_edit(|s: &mut App| &mut s.lists.paste)
        .build(k)
        .key("lists-paste");
    let paste = Button::new(tr("Paste"))
        .variant(ButtonVariant::GhostMuted)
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
        .variant(ButtonVariant::Neutral)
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
        .child(area)
        .child(row().gap(8.0).child(paste).child(import))
}

/// The name typed above, else "Imported list", numbered past any taken.
fn import_name(s: &App) -> String {
    let typed = s.lists.name.text.trim();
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
