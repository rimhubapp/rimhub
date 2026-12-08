//! Settings' Community data section, and the Details view's "Your rules" block (in the Load order
//! tab): the rules of your own that name the selected mod, and the buttons that add one.

use rune::{El, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Switch};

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
            Database::Rules => "Load-order rules players wrote, for mods whose files don't say enough. Sort follows them.".to_owned(),
            Database::WorksOn => format!(
                "Mods known to work on RimWorld {game} without listing it. They get no version advisory."
            ),
        };
        let held = s
            .community
            .summary(db)
            .unwrap_or_else(|| "Not downloaded".into());
        setting_row(
            db.title().into(),
            &format!("{what}\n{held}"),
            Switch::new(on)
                .label(db.title())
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
    let fetching = s.community.is_fetching();
    let any = s.community.rules.is_some() || s.community.works_on.is_some();
    let label = match (fetching, any) {
        (true, _) => "Downloading…",
        (false, true) => "Download again",
        (false, false) => "Download",
    };
    let all_off = Database::ALL.iter().all(|d| off.contains(d));
    let fetch = Button::new(label)
        .icon(&lucide::DOWNLOAD)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .disabled(fetching || all_off)
        .on_press(|s: &mut App| act(s, Action::CommunityFetch))
        .build(k)
        .key("settings-community-fetch");
    let kept = match &s.community.dir {
        Some(dir) => format!(" Kept in {}.", dir.display()),
        None => String::new(),
    };
    let problem = s.community.problem.as_ref().map(|why| {
        row()
            .key("settings-community-problem")
            .w_full()
            .gap(6.0)
            .child(icon(&lucide::CIRCLE_ALERT, 13.0).color(k.c.danger.fg))
            .child(
                text(format!("Last download failed: {why}"))
                    .font(k.ty.small)
                    .color(k.c.danger.fg)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
    });
    let n = s.yours.rules.len();
    let yours = match n {
        0 => "Your own load rules outrank both. Add one from a mod's Load order tab.".to_owned(),
        n => format!(
            "You have {n} load rule{} of your own: they outrank both. See them in a mod's Load order tab.",
            super::plural(n)
        ),
    };
    section("Community data", &lucide::LIBRARY, k)
        .key("settings-community")
        .child(hint(
            format!("Downloaded from GitHub only when you ask, never in the background.{kept}"),
            k,
        ))
        .children(switches)
        .child(row().gap(10.0).center_y().child(fetch))
        .children(problem)
        .child(hint(yours, k))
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
            (Some(_), Some(at)) if broken => format!("#{} · out of order", at + 1),
            (Some(_), Some(at)) => format!("#{}", at + 1),
            (_, None) if other.is_some() => "not active".into(),
            (_, None) => "not installed".into(),
            (None, Some(at)) => format!("#{}", at + 1),
        };
        let (first, then) = (first.clone(), then.clone());
        let what = if after { "After" } else { "Before" };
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
            .child(
                IconButton::new(&icons::CLOSE)
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .label(format!("Remove your rule: {what} {other_name}"))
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
            .control_size(ControlSize::Small)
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
                text(format!(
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
                    Button::new("Cancel")
                        .variant(ButtonVariant::GhostMuted)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut App| act(s, Action::UserRulePick { how: None }))
                        .build(k)
                        .key("details-yours-cancel"),
                ),
            ),
        None => row()
            .gap(4.0)
            .flex_wrap()
            .child(add("Load after…", Pick::After, "details-yours-after"))
            .child(add("Load before…", Pick::Before, "details-yours-before")),
    };
    let title = match rows.len() {
        0 => "YOUR RULES".to_owned(),
        n => format!("YOUR RULES ({n})"),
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
