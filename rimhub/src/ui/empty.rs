//! What a panel shows when it has nothing to show: a glyph, a line saying why, and what to do.
//! Both are given in English and looked up here, so every empty panel speaks the language.

use rune::{El, Icon, col, icon, text};
use rune_kit::Kit;

use crate::language::tr;

pub fn state(key: &str, glyph: &'static Icon, says: &str, hint: Option<&str>, k: &Kit) -> El {
    col()
        .key(key.to_owned())
        .w_full()
        .grow(1.0)
        .center()
        .gap(8.0)
        .padding(24.0)
        .child(
            col()
                .size(40.0, 40.0)
                .radius(20.0)
                .center()
                .fill(k.c.layer_02)
                .child(icon(glyph, 18.0).color(k.c.icon_faint)),
        )
        .child(
            text(tr(says).to_owned())
                .font(k.ty.ui_medium)
                .color(k.c.text_muted),
        )
        .children(hint.map(|h| {
            text(tr(h).to_owned())
                .font(k.ty.small)
                .color(k.c.text_faint)
                .align(rune::Align::Center)
                .wrap()
        }))
}
