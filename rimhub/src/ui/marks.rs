//! What's yours or unusual about a mod, wherever it shows: the quiet marks on its row (a note,
//! another copy installed, textures set aside), your note under Details' badges (and its editor),
//! and the Files tab's "Set aside", "Copies" and "Look alike" sections. The logic is in
//! `crate::notes`, `crate::hidden` and `crate::copies`; this only builds actions.

use crate::language::tr;
use crate::tr;
use rune::{El, Icon, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, IconButton, IconButtonVariant, Kit, TextArea,
    TextInput,
};

use super::{act, go, icons, lucide};
use crate::app::{Action, App};
use crate::model::Side;
use crate::workbench::DetailsTab;

pub fn group_overlay(s: &App, k: &Kit, overlays: &mut Vec<El>) {
    let Some(mods) = &s.notes.grouping else {
        return;
    };
    let mods = mods.clone();
    let submit = move |s: &mut App| {
        act(
            s,
            Action::ModGroup {
                mods: mods.clone(),
                tag: s.notes.group_name.text.clone(),
            },
        )
    };
    let enter = submit.clone();
    Dialog::new("mod-group", tr("Group under a new tag"))
        .width(400.0)
        .fit()
        .open(true)
        .on_close(|s: &mut App| act(s, Action::ModGroupCancel))
        .child(
            col().w_full().padding(16.0).child(
                TextInput::new(&s.notes.group_name)
                    .placeholder(tr("Tag name"))
                    .label(tr("Tag name"))
                    .width(None)
                    .autofocus()
                    .on_edit(|s: &mut App| &mut s.notes.group_name)
                    .on_submit(move |s: &mut App, _| enter(s))
                    .build(k)
                    .key("mod-group-name"),
            ),
        )
        .footer(
            row()
                .padding(12.0)
                .gap(8.0)
                .justify_end()
                .child(
                    Button::new(tr("Cancel"))
                        .variant(ButtonVariant::Ghost)
                        .on_press(|s: &mut App| act(s, Action::ModGroupCancel))
                        .build(k)
                        .key("mod-group-cancel"),
                )
                .child(
                    Button::new(tr("Group"))
                        .on_press(submit)
                        .build(k)
                        .key("mod-group-keep"),
                ),
        )
        .build(k, overlays);
}

/// Lucide's sticky-note, for a mod you wrote a note on.
pub static NOTE: Icon = Icon {
    name: "lucide-sticky-note",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M16 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2V8Z"/><path d="M15 3v4a2 2 0 0 0 2 2h4"/></g>"#,
};

/// Lucide's pencil, to write or edit a note.
pub static PENCIL: Icon = Icon {
    name: "lucide-pencil",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/></g>"#,
};

/// The row's marks: small faint glyphs, only for mods that have something to say. The row's
/// colour is left to errors and selection.
pub fn marks(s: &App, uid: u32, k: &Kit) -> Option<El> {
    let mut said = Vec::new();
    let mut glyphs = Vec::new();
    if s.note_of(uid).is_some() {
        said.push(tr("has your note").to_string());
        glyphs.push(&NOTE);
    }
    let copies = s.copies_of(uid).len();
    if copies > 0 {
        said.push(tr!("installed {} times", copies + 1));
        glyphs.push(&lucide::COPY);
    }
    let aside = s.set_aside(uid).len();
    if aside > 0 {
        said.push(crate::tr_n!(
            aside,
            "{} texture set aside",
            "{} textures set aside"
        ));
        glyphs.push(&lucide::EYE_OFF);
    }
    if glyphs.is_empty() {
        return None;
    }
    let words = said.join(", ");
    Some(
        glyphs.into_iter().fold(
            row()
                .key(format!("mod-{uid}-marks"))
                .role("img")
                .label(words.clone())
                .gap(4.0)
                .center_y()
                .help(capital(&words)),
            |r, g| r.child(icon(g, 11.0).color(k.c.text_faint)),
        ),
    )
}

fn capital(words: &str) -> String {
    let mut c = words.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// The note button in Details' action row.
pub fn note_button(s: &App, uid: u32, k: &Kit) -> El {
    let has = s.note_of(uid).is_some();
    IconButton::new(&PENCIL)
        .variant(IconButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .label(if has {
            tr("Edit your note")
        } else {
            tr("Write a note")
        })
        .on_press(move |s: &mut App| {
            act(
                s,
                Action::NoteEdit {
                    name: format!("#{uid}"),
                },
            )
        })
        .build(k)
        .key("details-note-edit")
}

/// Under Details' badges: your note (or its editor), and one line when the mod is installed
/// more than once. Nothing when there's neither.
pub fn under_badges(s: &App, uid: u32, k: &Kit) -> Option<El> {
    let note = if s.notes.editing == Some(uid) {
        Some(editor(s, uid, k))
    } else {
        s.note_of(uid).map(|n| {
            let mut c = col()
                .key("details-note")
                .role("button")
                .label(tr("Your note (click to edit)"))
                .focusable(true)
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(6.0)
                .radius(6.0)
                .fill(k.c.bg_accent.alpha(0.06))
                .border_sides([0.0, 0.0, 0.0, 2.0], k.c.bg_accent.alpha(0.55))
                .hover(k.c.hover)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::NoteEdit {
                            name: format!("#{uid}"),
                        },
                    )
                });
            if !n.text.is_empty() {
                c = c.child(
                    text(n.text.clone())
                        .font(k.ty.ui)
                        .color(k.c.text_base)
                        .wrap(),
                );
            }
            if !n.tags.is_empty() {
                c = c.child(row().gap(4.0).flex_wrap().children(n.tags.iter().map(|t| {
                    el().px(6.0).py(1.0).radius(4.0).fill(k.c.hover).child(
                        text(t.clone())
                            .font(k.ty.text_xsmall_medium)
                            .color(k.c.text_muted),
                    )
                })));
            }
            c
        })
    };
    let copies = crate::copies::verdict(s, uid).map(|said| {
        row()
            .key("details-copies-line")
            .role("button")
            .label(tr!("{} See the Files tab", said))
            .focusable(true)
            .w_full()
            .px(8.0)
            .py(5.0)
            .gap(8.0)
            .radius(5.0)
            .center_y()
            .fill(k.c.info.bg)
            .hover(k.c.hover)
            .child(icon(&lucide::COPY, 12.0).color(k.c.info.fg))
            .child(
                text(said)
                    .font(k.ty.small)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
            .on_press(|s: &mut App| {
                act(
                    s,
                    Action::DetailsTab {
                        tab: DetailsTab::Files,
                    },
                )
            })
    });
    if note.is_none() && copies.is_none() {
        return None;
    }
    Some(col().w_full().gap(8.0).children(note).children(copies))
}

fn editor(s: &App, uid: u32, k: &Kit) -> El {
    let keep = move |s: &mut App| {
        let (text, tags) = (s.notes.text.text.clone(), s.notes.tags.text.clone());
        act(
            s,
            Action::NoteSet {
                name: format!("#{uid}"),
                text,
                tags: Some(tags),
            },
        );
    };
    col()
        .key("details-note")
        .w_full()
        .gap(6.0)
        .child(
            TextArea::new(&s.notes.text)
                .placeholder(tr("Your note: why it's here, what to watch for"))
                .label(tr("Your note"))
                .width(None)
                .auto_grow(2, 6)
                .on_edit(|s: &mut App| &mut s.notes.text)
                .build(k)
                .key("details-note-text"),
        )
        .child(
            TextInput::new(&s.notes.tags)
                .placeholder(tr("Tags, e.g. raids, late game"))
                .label(tr("Tags"))
                .width(None)
                .on_edit(|s: &mut App| &mut s.notes.tags)
                .on_submit(move |s: &mut App, _: &mut Tx| keep(s))
                .build(k)
                .key("details-note-tags"),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    Button::new(tr("Keep note"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(keep)
                        .build(k)
                        .key("details-note-keep"),
                )
                .child(
                    Button::new(tr("Cancel"))
                        .variant(ButtonVariant::GhostMuted)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut App| act(s, Action::NoteCancel))
                        .build(k)
                        .key("details-note-cancel"),
                )
                .child(
                    text(tr("Only you see it. Empty removes it."))
                        .font(k.ty.text_xsmall)
                        .color(k.c.text_faint)
                        .shrink()
                        .min_w(0.0)
                        .wrap(),
                ),
        )
}

fn heading(label: String, k: &Kit) -> El {
    text(label.to_uppercase())
        .font(k.ty.text_xsmall_medium)
        .color(k.c.text_muted)
        .pb(4.0)
}

/// The Files tab's sections for this mod: textures set aside, its other copies, and mods whose
/// names say they may be it.
pub fn files(s: &App, uid: u32, k: &Kit) -> Vec<El> {
    let mut out = Vec::new();
    let aside = s.set_aside(uid);
    if !aside.is_empty() {
        out.push(set_aside(uid, &aside, s.hidden.busy(), k));
    }
    let copies = s.copies_of(uid);
    if !copies.is_empty() {
        out.push(copies_block(s, uid, &copies, k));
    }
    let lookalikes = s.lookalikes_of(uid);
    if !lookalikes.is_empty() {
        out.push(lookalikes_block(s, &lookalikes, k));
    }
    out
}

fn set_aside(uid: u32, files: &[String], busy: bool, k: &Kit) -> El {
    let n = files.len();
    let rows = files.iter().enumerate().map(|(i, file)| {
        let back = file.clone();
        row()
            .key(format!("details-aside-{i}"))
            .w_full()
            .px(6.0)
            .py(2.0)
            .gap(6.0)
            .radius(6.0)
            .center_y()
            .child(icon(&lucide::EYE_OFF, 12.0).color(k.c.text_faint))
            .child(
                text(file.clone())
                    .font(k.ty.small)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(
                IconButton::new(&icons::UNDO)
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .label(tr!("Put back {}", file))
                    .disabled(busy)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::UnhideFile {
                                name: format!("#{uid}"),
                                file: back.clone(),
                            },
                        )
                    })
                    .build(k)
                    .key(format!("details-aside-{i}-back")),
            )
    });
    col()
        .key("details-aside")
        .w_full()
        .gap(2.0)
        .child(heading(tr!("Set aside ({})", n), k))
        .child(
            text(tr!("Renamed with .rimstack-hidden, so the game skips {}. Nothing is deleted; Steam brings {} back when it updates the mod.", if n == 1 { "it" } else { "them" }, if n == 1 { "it" } else { "them" }))
            .font(k.ty.small)
            .color(k.c.text_muted)
            .wrap()
            .px(6.0)
            .pb(4.0),
        )
        .children(rows)
        .child(
            row().px(6.0).pt(4.0).child(
                Button::new(if n == 1 { tr("Put it back") } else { tr("Put all back") })
                    .icon(&icons::UNDO)
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .disabled(busy)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::UnhideAll {
                                name: format!("#{uid}"),
                            },
                        )
                    })
                    .build(k)
                    .key("details-aside-all"),
            ),
        )
}

fn copies_block(s: &App, uid: u32, others: &[u32], k: &Kit) -> El {
    let active = |u: u32| {
        s.mods
            .place(u)
            .is_some_and(|(side, _)| side == Side::Active)
    };
    let all: Vec<u32> = std::iter::once(uid).chain(others.iter().copied()).collect();
    let several_used = all.iter().filter(|&&u| active(u)).count() > 1;
    let rows = all.iter().map(|&u| {
        let m = s.mods.get(u);
        let version = m.map_or(String::new(), |m| m.version.clone());
        let used = active(u);
        let state = match (used, u == uid) {
            (true, true) => tr("in the load order · this one"),
            (true, false) => tr("in the load order"),
            (false, true) => tr("not active · this one"),
            (false, false) => tr("not active"),
        };
        let newer = all.iter().any(|&o| o != u && s.copy_newer(u, o));
        let offer = !used || several_used;
        let label = if several_used && used {
            tr("Keep only this")
        } else {
            tr("Use this copy")
        };
        row()
            .key(format!("details-copy-{u}"))
            .w_full()
            .px(6.0)
            .py(4.0)
            .gap(8.0)
            .radius(6.0)
            .center_y()
            .fill(if u == uid { k.c.hover } else { k.c.hover.alpha(0.0) })
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(
                        row()
                            .gap(6.0)
                            .center_y()
                            .child(
                                text(tr!("From the {}", s.copy_place(u)))
                                    .font(k.ty.ui)
                                    .color(k.c.text_base),
                            )
                            .children(newer.then(|| {
                                text(tr("newer"))
                                    .font(k.ty.text_xsmall_medium)
                                    .color(k.c.success.fg)
                            })),
                    )
                    .child(
                        text(tr!("{} · {}", super::panels::or_dash(&version), state))
                            .font(k.ty.text_xsmall)
                            .color(k.c.text_faint)
                            .truncate(),
                    ),
            )
            .flex_wrap()
            .children(crate::copy_removal::available(s, u).then(|| {
                Button::new(tr("Remove local copy"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut App| act(s, Action::CopyRemoveAsk { name: format!("#{u}") }))
                    .build(k)
                    .key(format!("details-copy-{u}-remove"))
            }))
            .children(offer.then(|| {
                Button::new(label)
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::CopyUse {
                                name: format!("#{u}"),
                            },
                        )
                    })
                    .build(k)
                    .key(format!("details-copy-{u}-use"))
                    .help(tr("The load order takes this copy in the other's place; the game gets it on Save"))
            }))
    });
    col()
        .key("details-copies")
        .w_full()
        .gap(2.0)
        .child(heading(tr!("Copies ({})", all.len()), k))
        .child(
            text(tr("The game loads the copy that's in the load order."))
                .font(k.ty.small)
                .color(k.c.text_muted)
                .wrap()
                .px(6.0)
                .pb(4.0),
        )
        .children(rows)
        .children(s.copy_removal.prompt(&all).map(|message| {
            col()
                .w_full()
                .gap(6.0)
                .child(text(message).font(k.ty.small).color(k.c.text_base).wrap())
                .child(
                    row()
                        .gap(6.0)
                        .flex_wrap()
                        .child(
                            Button::new(tr("Move to Recycle Bin"))
                                .variant(ButtonVariant::Neutral)
                                .on_press(|s: &mut App| act(s, Action::CopyRemoveConfirm))
                                .build(k)
                                .key("details-copy-remove-confirm"),
                        )
                        .child(
                            Button::new(tr("Cancel"))
                                .variant(ButtonVariant::Neutral)
                                .on_press(|s: &mut App| act(s, Action::CopyRemoveCancel))
                                .build(k)
                                .key("details-copy-remove-cancel"),
                        ),
                )
        }))
}

fn lookalikes_block(s: &App, uids: &[u32], k: &Kit) -> El {
    let rows = uids.iter().filter_map(|&u| {
        let m = s.mods.get(u)?;
        let where_ = match s.mods.place(u) {
            Some((Side::Active, at)) => format!("#{}", at + 1),
            _ => tr("not active").into(),
        };
        Some(
            row()
                .key(format!("details-lookalike-{u}"))
                .role("button")
                .label(tr!("Go to {}", m.name))
                .focusable(true)
                .w_full()
                .px(6.0)
                .py(3.0)
                .gap(6.0)
                .radius(6.0)
                .center_y()
                .hover(k.c.hover)
                .child(
                    text(m.name.clone())
                        .font(k.ty.ui)
                        .color(k.c.text_base)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(super::panels::or_dash(&m.author))
                        .font(k.ty.small)
                        .color(k.c.text_faint)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(text(where_).font(k.ty.text_xsmall).color(k.c.text_faint))
                .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                    go(
                        s,
                        Action::Select {
                            name: format!("#{u}"),
                        },
                        tx,
                    )
                }),
        )
    });
    col()
        .key("details-lookalikes")
        .w_full()
        .gap(2.0)
        .child(heading(tr("Look alike").into(), k))
        .child(
            text(tr("Other mods with this name: a fork or a re-upload, perhaps. Usually only one belongs in the load order."))
                .font(k.ty.small)
                .color(k.c.text_muted)
                .wrap()
                .px(6.0)
                .pb(4.0),
        )
        .children(rows)
}
