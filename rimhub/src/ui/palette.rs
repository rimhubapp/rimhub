//! The command palette's window: a modal over everything, a field to type in and the matches,
//! each with its shortcut. Up and Down move, Return runs, Escape closes.

use rune::{El, Key, KeyEvent, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Dialog, Keybind, KeybindVariant, Kit, ScrollBar, TextInput};

use super::act;
use crate::app::{Action, App};
use crate::palette::{Entry, matches};

/// Rows a list scrolls by, from `panels.rs`: the reveal lands the row near the top.
const LIST_ROW: f32 = 28.0;
const SHOWN: usize = 60;

fn primary() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    }
}

/// Runs the entry `at` for what's typed, then scrolls to a mod it went to and copies any text
/// it exported.
fn run_at(s: &mut App, at: usize, tx: &mut Tx) {
    let query = s.palette.query.text.clone();
    super::lists::act_copying(
        s,
        Action::PaletteRun {
            query,
            at: Some(at),
        },
        tx,
    );
    if let Some((side, row)) = s.palette.reveal.take() {
        let y = (row as f32 * LIST_ROW - 3.0 * LIST_ROW).max(0.0);
        tx.scroll_to(format!("list-{}", side.key()), 0.0, y);
    }
}

fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let n = matches(s, &s.palette.query.text).len().min(SHOWN);
    match ev.key {
        Key::Down | Key::Up if n > 0 => {
            let by = if ev.key == Key::Down { 1 } else { n - 1 };
            s.palette.at = (s.palette.at + by) % n;
            tx.scroll_into_view(format!("palette-item-{}", s.palette.at));
        }
        Key::Enter => run_at(s, s.palette.at.min(n.saturating_sub(1)), tx),
        Key::Escape => act(s, Action::PaletteClose),
        _ => return false,
    }
    true
}

pub fn overlay(s: &App, k: &Kit, layer: &mut Vec<El>) {
    if !s.palette.open {
        return;
    }
    let found = matches(s, &s.palette.query.text);
    let at = s.palette.at.min(found.len().saturating_sub(1));
    let field = TextInput::new(&s.palette.query)
        .placeholder("Type a command, or a mod's name to go to it")
        .label("Command palette")
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .width(None)
        .autofocus()
        .active_descendant(Some(format!("palette-item-{at}")))
        .on_edit(|s: &mut App| &mut s.palette.query)
        .on_change(|s: &mut App, _: &mut Tx| s.palette.at = 0)
        .on_key(on_key)
        .build(k)
        .key("palette-input");
    let rows = found.iter().take(SHOWN).enumerate().fold(
        col().key("palette-items").role("listbox").w_full().gap(1.0),
        |c, (i, e)| c.child(item(i, e, i == at, k)),
    );
    let empty = found.is_empty().then(|| {
        text("Nothing matches")
            .key("palette-empty")
            .font(k.ty.ui)
            .color(k.c.text_faint)
            .padding(12.0)
    });
    let hint = row()
        .key("palette-hint")
        .w_full()
        .gap(14.0)
        .px(14.0)
        .py(8.0)
        .border(1.0, k.c.border_weak)
        .child(hint_of(&["↑", "↓"], "move", k))
        .child(hint_of(&["Enter"], "run", k))
        .child(hint_of(&["Esc"], "close", k))
        .child(el().grow(1.0))
        .child(
            text(format!(
                "{} match{}",
                found.len(),
                if found.len() == 1 { "" } else { "es" }
            ))
            .key("palette-count")
            .font(k.ty.small)
            .color(k.c.text_faint),
        );
    let body = col()
        .key("palette")
        .w_full()
        .child(el().w_full().padding(10.0).child(field))
        .child(
            col()
                .w_full()
                .max_h(420.0)
                .px(6.0)
                .pb(6.0)
                .scroll(ScrollSpec::default())
                .child(rows)
                .children(empty)
                .scroll_bar(k),
        )
        .child(hint);
    Dialog::new("palette-dialog", "Command palette")
        .header(false)
        .width(640.0)
        .fit()
        .open(true)
        .on_close(|s: &mut App| act(s, Action::PaletteClose))
        .child(body)
        .build(k, layer);
}

fn hint_of(keys: &[&str], says: &str, k: &Kit) -> El {
    row()
        .gap(6.0)
        .center_y()
        .child(Keybind::new(keys).variant(KeybindVariant::Ghost).build(k))
        .child(
            text(says.to_string())
                .font(k.ty.small)
                .color(k.c.text_faint),
        )
}

fn item(i: usize, e: &Entry, on: bool, k: &Kit) -> El {
    let keys: Vec<&str> = e
        .keys
        .iter()
        .map(|&key| if key == "Mod" { primary() } else { key })
        .collect();
    let mut r = row()
        .key(format!("palette-item-{i}"))
        .role("option")
        .label(e.label.clone())
        .a11y_selected(on)
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(10.0)
        .radius(6.0)
        .center_y()
        .hover(k.c.hover)
        .child(
            text(e.label.clone())
                .font(k.ty.ui)
                .color(k.c.text_strong)
                .shrink()
                .truncate(),
        )
        .child(el().grow(1.0))
        .child(
            text(e.group)
                .font(k.ty.small)
                .color(k.c.text_faint)
                .shrink()
                .truncate(),
        )
        .children((!keys.is_empty()).then(|| Keybind::new(&keys).build(k)))
        .on_press_tx(move |s: &mut App, tx| run_at(s, i, tx));
    if on {
        r = r.fill(k.c.bg_accent.alpha(0.28));
    }
    r
}
