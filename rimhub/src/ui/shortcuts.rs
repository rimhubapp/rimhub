//! The Keyboard page (F1, or `?` outside a text field): every key RimHub answers, in the groups
//! RimStack's page has, as a modal over the window. Escape or Close puts it away.

use crate::language::tr;
use rune::{El, ScrollSpec, col, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, Keybind, KeybindVariant, Kit};

use super::act;
use super::palette::primary;
use crate::app::{Action, App};

/// One line of the page: the keys (each its own cap, `+` joining the ones pressed together) and
/// what they do. Groups and descriptions are passed through `tr`; key names are the keycaps'.
struct Line {
    keys: &'static [&'static [&'static str]],
    says: String,
}

fn line(keys: &'static [&'static [&'static str]], says: &str) -> Line {
    Line {
        keys,
        says: says.to_owned(),
    }
}

/// `Mod` stands for Ctrl (⌘ on a Mac), as the palette writes it.
fn groups() -> Vec<(String, Vec<Line>)> {
    vec![
        (
            tr("Everywhere").to_owned(),
            vec![
                line(&[&["Alt", "←"]], tr("Back")),
                line(&[&["Mod", "K"]], tr("Search mods, commands and settings")),
                line(
                    &[&["Mod", "1"], &["Mod", "2"], &["…"]],
                    tr("Go to a screen"),
                ),
                line(
                    &[&["Mod", "Shift", "F"]],
                    tr("Search the text of mods' files"),
                ),
                line(&[&["Mod", "F"]], tr("Search this screen")),
                line(&[&["Ctrl", "Tab"]], tr("Next screen")),
                line(&[&["Mod", "J"]], tr("Open or minimise the assistant")),
                line(&[&["F1"], &["?"]], tr("This page")),
                line(&[&["Esc"]], tr("Close, cancel, clear the selection")),
            ],
        ),
        (
            tr("Load order").to_owned(),
            vec![
                line(&[&["Mod", "S"]], tr("Save")),
                line(&[&["Mod", "Z"]], tr("Undo")),
                line(&[&["Mod", "Shift", "Z"], &["Mod", "Y"]], tr("Redo")),
                line(&[&["F8"]], tr("Step to the next issue")),
                line(&[&["Shift", "F8"]], tr("Previous issue")),
            ],
        ),
        (
            tr("A list of mods").to_owned(),
            vec![
                line(&[&["↑"], &["↓"]], tr("Select the mod above or below")),
                line(&[&["Enter"]], tr("Activate or deactivate")),
                line(
                    &[&["Alt", "↑"], &["Alt", "↓"]],
                    tr("Move the mod one place"),
                ),
                line(
                    &[&["Mod", "Click"]],
                    tr("Add or remove one from the selection"),
                ),
                line(&[&["Shift", "Click"]], tr("Select through")),
                line(&[&["Mod", "A"]], tr("Select every mod shown")),
                line(&[&["Mod", "I"]], tr("Invert the selection")),
                line(&[&["T"]], tr("Type its tags")),
                line(&[&["N"]], tr("Type its note")),
                line(&[&["Menu"], &["Shift", "F10"]], tr("The mod's menu")),
                line(
                    &[&["Mod", "←"], &["Mod", "→"]],
                    tr("Move a column, on its heading"),
                ),
            ],
        ),
    ]
}

fn caps(keys: &[&str], k: &Kit) -> El {
    let shown: Vec<String> = keys
        .iter()
        .map(|key| match *key {
            "Mod" => primary().to_owned(),
            "Click" => tr("Click").to_owned(),
            "Menu" => tr("Menu").to_owned(),
            "Esc" => tr("Esc").to_owned(),
            "Enter" => tr("Enter").to_owned(),
            other => other.to_owned(),
        })
        .collect();
    let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
    Keybind::new(&shown)
        .variant(KeybindVariant::Neutral)
        .build(k)
}

fn entry(g: usize, n: usize, l: &Line, k: &Kit) -> El {
    let alternatives = l
        .keys
        .iter()
        .fold(row().w(210.0).gap(4.0).flex_wrap().center_y(), |r, keys| {
            r.child(caps(keys, k))
        });
    row()
        .key(format!("keys-{g}-{n}"))
        .role("listitem")
        .label(l.says.clone())
        .w_full()
        .gap(12.0)
        .center_y()
        .child(alternatives)
        .child(
            text(l.says.clone())
                .font(k.ty.small)
                .color(k.c.text_base)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
}

pub fn overlay(s: &App, k: &Kit, layer: &mut Vec<El>) {
    if !s.mod_menu.keys_open {
        return;
    }
    let sections = groups().into_iter().enumerate().fold(
        col().key("keys-groups").w_full().gap(16.0).padding(16.0),
        |c, (g, (title, lines))| {
            let rows = lines
                .iter()
                .enumerate()
                .fold(col().w_full().gap(6.0), |c, (n, l)| {
                    c.child(entry(g, n, l, k))
                });
            c.child(
                col()
                    .key(format!("keys-group-{g}"))
                    .role("group")
                    .label(title.clone())
                    .w_full()
                    .gap(8.0)
                    .child(
                        text(title.clone())
                            .font(k.ty.small_medium)
                            .color(k.c.text_strong),
                    )
                    .child(rows),
            )
        },
    );
    Dialog::new("keys-dialog", tr("Keyboard shortcuts"))
        .width(640.0)
        .fit()
        .open(true)
        .on_close(|s: &mut App| act(s, Action::ShortcutsClose))
        .child(
            col()
                .w_full()
                .max_h(560.0)
                .scroll(ScrollSpec::default())
                .child(sections),
        )
        .footer(
            row().padding(12.0).gap(8.0).justify_end().child(
                Button::new(tr("Close"))
                    .variant(ButtonVariant::Neutral)
                    .on_press(|s: &mut App| act(s, Action::ShortcutsClose))
                    .build(k)
                    .key("keys-close"),
            ),
        )
        .build(k, layer);
}
