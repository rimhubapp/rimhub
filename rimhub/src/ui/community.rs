//! Settings' Community data section, and the Details view's "Your rules" block (in the Load order
//! tab): the rules of your own that name the selected mod, and the buttons that add one.

use crate::language::tr;
use crate::{tr, tr_n};
use rune::{El, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Switch, TextInput,
};

use super::settings::{hint, section, setting_row};
use super::{act, icons, lucide};
use crate::app::{Action, App};
use crate::community::Database;
use crate::model::{Side, rule_key};
use crate::yours::Pick;

pub fn settings(s: &App, k: &Kit) -> El {
    let off = &s.settings.prefs.databases_off;
    let game = s.mods.current_game();
    let switches = Database::ALL.map(|db| {
        let on = !off.contains(&db);
        let what = match db {
            Database::Rules => tr("Load-order rules players wrote, for mods whose files don't say enough. Sort follows them.").to_owned(),
            Database::WorksOn => tr!("Mods known to work on RimWorld {} without listing it. They get no version advisory.", game),
            Database::Replacements => tr("Maintained versions of abandoned mods (Use This Instead). Issues and Details suggest them.").to_owned(),
            Database::Names => tr("Names of Workshop mods you don't have, so a missing requirement shows its name and can be fetched. A large download.").to_owned(),
            Database::Reports => tr!("How many players say a mod works on RimWorld {}, from your reports server. Rows and Details show it; it never stops a launch.", game),
        };
        let held = s
            .community
            .summary(db)
            .unwrap_or_else(|| tr("Not downloaded").into());
        super::settings::switch_row(
            tr(db.title()).into(),
            &format!("{what}\n{held}"),
            Switch::new(on)
                .label(tr(db.title()))
                .hide_label()
                .on_toggle(move |s: &mut App| {
                    let on = s.settings.prefs.databases_off.contains(&db);
                    act(s, Action::DatabaseToggle { database: db, on })
                })
                .build(k)
                .key(format!("settings-db-{}", db.key())),
            k,
        )
    });
    let ask = super::settings::switch_row(
        tr("Ask after games").into(),
        tr(
            "After a game you started from RimHub ends, ask whether its mods worked. While it runs, Answer about mods next to Play lets you answer early. You can also mark mods at any time from their menu, the About tab, or the answers page. Nothing is sent without your say-so.",
        ),
        Switch::new(s.settings.prefs.ask_after_games)
            .label(tr("Ask after games"))
            .hide_label()
            .on_toggle(|s: &mut App| {
                // Turning it on shows the privacy note first.
                match s.settings.prefs.ask_after_games {
                    true => act(s, Action::ReportsAsk { on: false }),
                    false => act(s, Action::ReportsNote),
                }
            })
            .build(k)
            .key("settings-ask-after-games"),
        k,
    );
    let pending = crate::reports::pending_count(s);
    let answers_said = match pending {
        0 => tr!("Mark whether mods worked and review what to send. Works even when Ask after games is off.").to_owned(),
        n => tr_n!(
            n,
            "Mark whether mods worked and review what to send. {} answer is waiting to be sent. Works even when Ask after games is off.",
            "Mark whether mods worked and review what to send. {} answers are waiting to be sent. Works even when Ask after games is off."
        ),
    };
    let answers = setting_row(
        tr("Mod answers").into(),
        &answers_said,
        Button::new(tr("Open answers"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press(|s: &mut App| act(s, Action::AnswersOpen))
            .build(k)
            .key("settings-answers-open"),
        k,
    );
    let sending = reports(s, k);
    let fetching = s.community.is_fetching();
    let any = Database::ALL.iter().any(|&d| s.community.has(d));
    let label = match (fetching, any) {
        (true, _) => tr("Downloading…"),
        (false, true) => tr("Download again"),
        (false, false) => tr("Download"),
    };
    let all_off = Database::ALL.iter().all(|d| off.contains(d));
    let fetch = Button::new(label)
        .icon(&lucide::DOWNLOAD)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .disabled(fetching || all_off)
        .on_press(|s: &mut App| act(s, Action::CommunityFetch))
        .build(k)
        .key("settings-community-fetch");
    let kept = match &s.community.dir {
        Some(dir) => tr!(" Kept in {}.", dir.display()),
        None => String::new(),
    };
    let problem = s.community.problem.as_ref().map(|why| {
        row()
            .key("settings-community-problem")
            .w_full()
            .gap(6.0)
            .child(icon(&lucide::CIRCLE_ALERT, 13.0).color(k.c.danger.fg))
            .child(
                text(tr!("Last download failed: {}", why))
                    .font(k.ty.small)
                    .color(k.c.danger.fg)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
    });
    let n = s.yours.rules.len();
    let yours = match n {
        0 => tr("Custom rules take priority. Edit them under Load order.").to_owned(),
        n => crate::tr_n!(
            n,
            "You have {} load rule of your own: they outrank both. See them in a mod's Load order tab.",
            "You have {} load rules of your own: they outrank both. See them in a mod's Load order tab."
        ),
    };
    // RimSort's own rules, offered only when RimSort keeps some (found once, at start).
    let import = s.yours.rimsort.as_ref().map(|_| {
        let importing = s.yours.is_importing();
        setting_row(
            tr("RimSort's own rules").into(),
            tr("Import missing RimSort rules. Existing rules are preserved."),
            Button::new(if importing {
                tr("Importing…")
            } else {
                tr("Import")
            })
            .icon(&lucide::DOWNLOAD)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .disabled(importing)
            .on_press(|s: &mut App| act(s, Action::UserRulesImport))
            .build(k)
            .key("settings-yours-import")
            .label(tr("Import RimSort's own rules")),
            k,
        )
    });
    // RimSort's tags, offered only when its instance database was found.
    let import_tags = s.rimsort_tags.source.as_ref().map(|_| {
        let importing = s.rimsort_tags.is_importing();
        setting_row(
            tr("RimSort tags").into(),
            tr("Add RimSort's mod tags to your notes. Existing tags are kept."),
            row()
                .gap(8.0)
                .center_y()
                .child(
                    Button::new(if importing {
                        tr("Importing…")
                    } else {
                        tr("Import tags from RimSort")
                    })
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Large)
                    .disabled(importing)
                    .on_press(|s: &mut App| act(s, Action::RimSortTagsImport))
                    .build(k)
                    .key("settings-rimsort-tags-import")
                    .label(tr("Import tags from RimSort")),
                )
                .children(s.rimsort_tags.added.is_some().then(|| {
                    Button::new(tr("Undo import"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Large)
                        .disabled(importing)
                        .on_press(|s: &mut App| act(s, Action::RimSortTagsUndo))
                        .build(k)
                        .key("settings-rimsort-tags-undo")
                        .help(tr(
                            "Remove the tags the last import added. Tags you set stay.",
                        ))
                })),
            k,
        )
    });
    let ignored = s.settings.prefs.replacements_ignored.len();
    let unignore = (ignored > 0).then(|| {
        setting_row(
            tr("Ignored replacements").into(),
            &tr_n!(
                ignored,
                "{} mod won't get a replacement suggested.",
                "{} mods won't get a replacement suggested."
            ),
            Button::new(tr("Suggest again"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Large)
                .on_press(|s: &mut App| act(s, Action::ReplacementIgnore { name: None }))
                .build(k)
                .key("settings-replacements-unignore"),
            k,
        )
    });
    section(tr("Community data"), &lucide::LIBRARY, k)
        .key("settings-community")
        .child(hint(
            tr!(
                "Downloaded from GitHub only when you ask, never in the background.{}",
                kept
            ),
            k,
        ))
        .children(switches)
        .child(ask)
        .child(answers)
        .child(sending)
        .child(row().gap(10.0).center_y().child(fetch))
        .children(problem)
        .children(unignore)
        .child(hint(yours, k))
        .children(import)
        .children(import_tags)
}

/// Where answers go, and the anonymous install ID they carry.
fn reports(s: &App, k: &Kit) -> El {
    let url = TextInput::new(&s.reports.url_edit)
        .placeholder(tr("https://…"))
        .label(tr("Reports server"))
        .width(Some(260.0))
        .on_edit(|s: &mut App| &mut s.reports.url_edit)
        .on_submit(|s: &mut App, _: &mut Tx| {
            let url = s.reports.url_edit.text.clone();
            act(s, Action::ReportsUrl { url });
        })
        .build(k)
        .key("settings-reports-url");
    // What the server said when the address was set, under the field.
    use crate::reports::Health;
    let status = crate::reports::shown_health(s).map(|health| {
        let (mark, said, color) = match health {
            Health::Checking => (None, tr("Checking…"), k.c.text_muted),
            Health::Answered => (
                Some(&lucide::CHECK),
                tr("Saved. The server answered."),
                k.c.success.fg,
            ),
            Health::Failed => (
                Some(&lucide::ALERT),
                tr("Saved, but the server didn't answer."),
                k.c.warning.fg,
            ),
        };
        row()
            .key("settings-reports-check")
            .gap(5.0)
            .center_y()
            .children(mark.map(|m| icon(m, 12.0).color(color)))
            .child(
                text(said)
                    .font(k.ty.small)
                    .color(color)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
    });
    let control = col().w(260.0).gap(4.0).child(url).children(status);
    let server = setting_row(
        tr("Reports server").into(),
        tr(
            "The server your answers are sent to. Clear the address and nothing is sent. Press Enter to save it.",
        ),
        control,
        k,
    );
    let hash = s.reports.hash();
    let shown = match &hash {
        Some(hash) => hash.clone(),
        None => tr("none yet: made when you first review answers").to_owned(),
    };
    let buttons = row()
        .gap(6.0)
        .flex_wrap()
        .child(
            Button::new(tr("Copy"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Large)
                .disabled(hash.is_none())
                .on_press(|s: &mut App| act(s, Action::ReportsInstallHash { copy: true }))
                .build(k)
                .key("settings-reports-copy")
                .label(tr("Copy the install ID")),
        )
        .child(
            Button::new(tr("Forget and delete my answers"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Large)
                .disabled(hash.is_none() || s.reports.busy())
                .on_press(|s: &mut App| act(s, Action::ReportsForgetInstall { delete_first: true }))
                .build(k)
                .key("settings-reports-forget-delete")
                .help(tr(
                    "Asks the server to delete the answers sent with this ID, then makes a new ID",
                )),
        )
        .child(
            Button::new(tr("Forget without deleting"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Large)
                .disabled(hash.is_none() || s.reports.busy())
                .on_press(|s: &mut App| {
                    act(
                        s,
                        Action::ReportsForgetInstall {
                            delete_first: false,
                        },
                    )
                })
                .build(k)
                .key("settings-reports-forget")
                .help(tr(
                    "Makes a new ID. Answers sent before stay on the server until they age out",
                )),
        );
    let waiting = s.reports.store.outbox.len();
    let kept = (waiting > 0).then(|| {
        hint(
            tr_n!(
                waiting,
                "{} report is waiting to be sent",
                "{} reports are waiting to be sent"
            ),
            k,
        )
    });
    col()
        .key("settings-reports")
        .w_full()
        .gap(8.0)
        .child(server)
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text(tr("Install ID"))
                        .font(k.ty.ui)
                        .color(k.c.text_base),
                )
                .child(
                    text(shown)
                        .key("settings-reports-hash")
                        .font(k.ty.mono)
                        .color(k.c.text_muted)
                        .wrap(),
                )
                .child(hint(
                    tr("A random code made by this copy of RimHub, not linked to you. Name it if you ask for your answers to be deleted.")
                        .to_owned(),
                    k,
                ))
                .child(buttons),
        )
        .children(kept)
}

/// The mod suggested instead of `uid`: its name, the versions it's for, and the buttons that
/// get it, open its page, or stop suggesting it. Shown in Details under the badges.
pub fn replaced(s: &App, uid: u32, k: &Kit) -> Option<El> {
    let new = crate::community::replacement(s, uid)?;
    let versions = match new.versions.is_empty() {
        true => String::new(),
        false => tr!(" · for {}", new.versions.join(", ")),
    };
    let by = match new.author.is_empty() {
        true => String::new(),
        false => tr!(" by {}", new.author),
    };
    let (id, name) = (new.workshop_id.clone(), new.name.clone());
    let mut buttons = row().gap(4.0).flex_wrap().child(
        Button::new(tr("Get it"))
            .icon(&lucide::DOWNLOAD)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::FindDependency {
                        package_id: id.clone(),
                    },
                )
            })
            .build(k)
            .key("details-replaced-get")
            .label(tr!("Get {} in Downloads", name)),
    );
    // A made-up replacement has no page to open.
    if s.game.is_some() {
        buttons = buttons.child(
            Button::new(tr("Workshop page"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Large)
                .on_press_tx(move |s: &mut App, tx: &mut rune::Tx| {
                    act(
                        s,
                        Action::ReplacementOpen {
                            name: format!("#{uid}"),
                        },
                    );
                    super::open_pending(s, tx);
                })
                .build(k)
                .key("details-replaced-open"),
        );
    }
    buttons = buttons.child(
        Button::new(tr("Ignore"))
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| {
                act(
                    s,
                    Action::ReplacementIgnore {
                        name: Some(format!("#{uid}")),
                    },
                )
            })
            .build(k)
            .key("details-replaced-ignore")
            .label(tr("Don't suggest a replacement for this mod again")),
    );
    Some(
        col()
            .key("details-replaced")
            .w_full()
            .px(8.0)
            .py(6.0)
            .gap(6.0)
            .radius(5.0)
            .fill(k.c.info.bg)
            .border_sides([0.0, 0.0, 0.0, 2.0], k.c.info.fg)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(icon(&lucide::INFO, 13.0).color(k.c.info.fg))
                    .child(
                        text(tr!("Replaced by {}{}{}", new.name, by, versions))
                            .font(k.ty.small_medium)
                            .color(k.c.text_base)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    ),
            )
            .child(buttons),
    )
}

/// Issues' "Have a replacement" group: each active mod with a newer version suggested, with
/// buttons to get it or stop suggesting it.
pub fn issues_replacements(s: &App, k: &Kit) -> Option<El> {
    let uids = crate::community::replaced(s);
    if uids.is_empty() {
        return None;
    }
    let rows = uids.iter().filter_map(|&uid| {
        let old = s.mods.get(uid)?;
        let new = crate::community::replacement(s, uid)?;
        let said = format!("{} → {}", old.name, new.name);
        let id = new.workshop_id.clone();
        let selected = s.selected == Some(uid);
        let mut r = row()
            .key(format!("issues-replacement-{uid}"))
            .role("button")
            .label(tr!("{} has a replacement: {}", old.name, new.name))
            .w_full()
            .px(8.0)
            .py(5.0)
            .gap(8.0)
            .radius(5.0)
            .center_y()
            .hover(k.c.hover)
            .child(el().size(6.0, 6.0).radius(3.0).fill(k.c.info.fg))
            .child(
                text(said)
                    .font(k.ty.small)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(
                Button::new(tr("Get"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Large)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::FindDependency {
                                package_id: id.clone(),
                            },
                        )
                    })
                    .build(k)
                    .key(format!("issues-replacement-{uid}-get"))
                    .label(tr!("Get {} in Downloads", new.name)),
            )
            .child(
                IconButton::new(&lucide::EYE_OFF)
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(ControlSize::Large)
                    .label(tr!("Don't suggest a replacement for {} again", old.name))
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::ReplacementIgnore {
                                name: Some(format!("#{uid}")),
                            },
                        )
                    })
                    .build(k)
                    .key(format!("issues-replacement-{uid}-ignore")),
            )
            .on_press_tx(move |s: &mut App, tx: &mut rune::Tx| {
                super::go(
                    s,
                    Action::Select {
                        name: format!("#{uid}"),
                    },
                    tx,
                );
            });
        if selected {
            r = r.fill(super::rows::selected_fill(k));
        }
        Some(r)
    });
    Some(
        col()
            .key("issues-replacements")
            .w_full()
            .gap(6.0)
            .child(
                text(tr!("Have a replacement · {}", uids.len()))
                    .font(k.ty.small_medium)
                    .color(k.c.text_muted),
            )
            .child(rows.fold(col().gap(2.0), |c, r| c.child(r))),
    )
}

/// The selected mod's rules of your own, each with its remove button, and the buttons that add
/// one by clicking the other mod.
pub fn your_rules(s: &App, uid: u32, k: &Kit) -> El {
    let Some(m) = s.mods.get(uid) else {
        return el();
    };
    let me = rule_key(m);
    // The mod each key names, among both lists: an installed mod's package ID, or its name.
    let named = |key: &str| {
        Side::ALL
            .into_iter()
            .flat_map(|side| s.mods.list(side).iter().copied())
            .find(|&u| s.mods.get(u).is_some_and(|o| rule_key(o) == key))
    };
    let place = |u: Option<u32>| {
        u.and_then(|u| s.mods.place(u))
            .and_then(|(side, at)| (side == Side::Active).then_some(at))
    };
    let mine = place(Some(uid));
    let rows = s.yours.naming(&me).enumerate().map(|(i, (first, then))| {
        let after = then == &me;
        let other_key = if after { first } else { then };
        let other = named(other_key);
        let other_name = other
            .and_then(|u| s.mods.get(u))
            .map_or(other_key.clone(), |o| o.name.clone());
        let broken = match (mine, place(other)) {
            (Some(me), Some(them)) => (me < them) == after,
            _ => false,
        };
        let state = match (mine, place(other)) {
            (Some(_), Some(at)) if broken => tr!("#{} · out of order", at + 1),
            (Some(_), Some(at)) => format!("#{}", at + 1),
            (_, None) if other.is_some() => tr("not active").into(),
            (_, None) => tr("not installed").into(),
            (None, Some(at)) => format!("#{}", at + 1),
        };
        // The mod that has to go lower: this one when it should load after, else the other.
        let fix = broken
            .then_some(if after { Some(uid) } else { other })
            .flatten()
            .map(|lower| {
                Button::new(tr("Move"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Large)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::UserRuleFix {
                                name: format!("#{lower}"),
                            },
                        )
                    })
                    .build(k)
                    .key(format!("details-yours-{i}-fix"))
                    .label(tr!("Move to keep your rule with {}", other_name))
            });
        let (first, then) = (first.clone(), then.clone());
        let what = if after { tr("After") } else { tr("Before") };
        row()
            .key(format!("details-yours-{i}"))
            .w_full()
            .px(6.0)
            .py(2.0)
            .gap(6.0)
            .radius(6.0)
            .center_y()
            .children(broken.then(|| icon(&lucide::SORT, 12.0).color(k.c.warning.fg)))
            .child(text(what).font(k.ty.small).color(k.c.text_faint))
            .child(
                text(other_name.clone())
                    .font(k.ty.ui)
                    .color(if broken {
                        k.c.warning.fg
                    } else {
                        k.c.text_base
                    })
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(text(state).font(k.ty.text_xsmall).color(k.c.text_faint))
            .children(fix)
            .child(
                IconButton::new(&icons::CLOSE)
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(ControlSize::Large)
                    .label(tr!("Remove your rule: {} {}", what, other_name))
                    .on_press(move |s: &mut App| {
                        // Rules from RimStack can name mods no longer installed: remove by key.
                        act(
                            s,
                            Action::UserRuleRemove {
                                first: first.clone(),
                                then: then.clone(),
                            },
                        )
                    })
                    .build(k)
                    .key(format!("details-yours-{i}-remove")),
            )
    });
    let rows: Vec<El> = rows.collect();
    let waiting = s.yours.picking.filter(|(owner, _)| *owner == uid);
    let add = |label: &str, how: Pick, key: &str| {
        Button::new(label)
            .icon(&lucide::PLUS)
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Large)
            .on_press(move |s: &mut App| act(s, Action::UserRulePick { how: Some(how) }))
            .build(k)
            .key(key.to_owned())
    };
    let controls = match waiting {
        Some((_, how)) => col()
            .px(6.0)
            .w_full()
            .gap(6.0)
            .child(
                text(tr!(
                    "Click the mod {} should load {} · Escape cancels",
                    m.name,
                    if how == Pick::After {
                        "after"
                    } else {
                        "before"
                    }
                ))
                .key("details-yours-waiting")
                .font(k.ty.small)
                .color(k.c.info.fg)
                .wrap(),
            )
            .child(
                row().child(
                    Button::new(tr("Cancel"))
                        .variant(ButtonVariant::GhostMuted)
                        .control_size(ControlSize::Large)
                        .on_press(|s: &mut App| act(s, Action::UserRulePick { how: None }))
                        .build(k)
                        .key("details-yours-cancel"),
                ),
            ),
        None => row()
            .gap(4.0)
            .flex_wrap()
            .child(add(tr("Load after…"), Pick::After, "details-yours-after"))
            .child(add(
                tr("Load before…"),
                Pick::Before,
                "details-yours-before",
            )),
    };
    let title = match rows.len() {
        0 => tr("YOUR RULES").to_owned(),
        n => tr!("YOUR RULES ({})", n),
    };
    col()
        .key("details-yours")
        .w_full()
        .gap(2.0)
        .child(
            text(title)
                .font(k.ty.text_xsmall_medium)
                .color(k.c.text_muted)
                .pb(4.0),
        )
        .children(rows)
        .child(controls)
}
