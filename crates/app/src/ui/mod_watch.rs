use crate::words::put;
use gpui::{App, Context};
use rimstack_core::{rimworld::workshop, say};
use std::collections::BTreeMap;

type Watched = BTreeMap<String, u64>;
const KEY: &str = "watchedMods";

fn watched(cx: &App) -> Watched {
    super::app(cx)
        .settings()
        .get(KEY)
        .and_then(|value| serde_json::from_str(value).ok())
        .unwrap_or_default()
}

pub(super) fn contains(id: &str, cx: &App) -> bool {
    watched(cx).contains_key(id)
}

pub(super) fn toggle(id: &str, updated: u64, cx: &mut App) {
    if !workshop::is_id(id) {
        return;
    }
    let mut mods = watched(cx);
    let watching = mods.remove(id).is_none();
    if watching {
        mods.insert(id.to_owned(), updated);
    }
    if save(&mods, cx) {
        let text = if watching {
            say!("Watching this mod for updates")
        } else {
            say!("Stopped watching this mod")
        };
        super::notices::say(put(&text), super::notices::Tone::Ok, cx);
    }
}

fn save(mods: &Watched, cx: &mut App) -> bool {
    let value = serde_json::to_string(mods).expect("Workshop ids and timestamps serialize");
    match super::app(cx).keep_setting(KEY, &value) {
        Ok(()) => true,
        Err(error) => {
            super::notices::say(put(error.sentence()), super::notices::Tone::Err, cx);
            false
        }
    }
}

pub(super) fn check<T: 'static>(cx: &mut Context<T>) {
    let before = watched(cx);
    if before.is_empty() {
        return;
    }
    crate::jobs::run(
        "watched Workshop mods",
        cx,
        move || {
            let ids = before.keys().cloned().collect::<Vec<_>>();
            workshop::fetch_details(&ids).map(|found| (before, found))
        },
        |_, result, cx| {
            let Ok((before, found)) = result else { return };
            let mut current = watched(cx);
            let (changed, alerts) = advance(&before, &mut current, found);
            if changed && save(&current, cx) {
                if let [(name, id)] = alerts.as_slice() {
                    let id = id.clone();
                    super::notices::offer(
                        put(&say!("{} was updated on the Workshop", name.clone())),
                        put(&say!("Change notes")),
                        move |_, cx| cx.open_url(&super::change_notes(&id)),
                        cx,
                    );
                } else if !alerts.is_empty() {
                    let summary = rimstack_core::say_n!(
                        alerts.len(),
                        "{} watched mod was updated on the Workshop",
                        "{} watched mods were updated on the Workshop"
                    );
                    super::notices::offer(
                        put(&summary),
                        put(&say!("Change notes")),
                        move |window, cx| {
                            super::prompt::ask(
                                super::prompt::Question {
                                    title: put(&say!("Watched mod updates")),
                                    lines: alerts
                                        .iter()
                                        .map(|(name, id)| {
                                            super::prompt::Line::Link(
                                                name.clone(),
                                                super::change_notes(id),
                                            )
                                        })
                                        .collect(),
                                    label: put(&say!("Done")),
                                    danger: false,
                                    run: Box::new(|_, _| {}),
                                },
                                window,
                                cx,
                            )
                        },
                        cx,
                    );
                }
            }
        },
    );
}

fn advance(
    before: &Watched,
    current: &mut Watched,
    found: Vec<workshop::Details>,
) -> (bool, Vec<(String, String)>) {
    let mut alerts = Vec::new();
    let mut changed = false;
    for mod_info in found {
        let Some(last) = current.get_mut(&mod_info.id) else {
            continue;
        };
        if before.get(&mod_info.id) != Some(last) || mod_info.updated <= *last {
            continue;
        }
        if *last != 0 {
            alerts.push((mod_info.title, mod_info.id));
        }
        *last = mod_info.updated;
        changed = true;
    }
    (changed, alerts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watched_updates_alert_once_and_unknown_timestamps_establish_a_baseline() {
        let mut watched = Watched::from([("1".into(), 12), ("2".into(), 0), ("3".into(), 30)]);
        let before = watched.clone();
        let item = |id: &str, updated| workshop::Details {
            id: id.into(),
            title: format!("Mod {id}"),
            updated,
            ..Default::default()
        };
        let found = vec![item("1", 20), item("2", 20), item("3", 20), item("4", 2)];
        let (changed, alerts) = advance(&before, &mut watched, found.clone());
        assert!(changed);
        assert_eq!(alerts, [("Mod 1".into(), "1".into())]);
        assert_eq!(
            watched,
            Watched::from([("1".into(), 20), ("2".into(), 20), ("3".into(), 30)])
        );
        assert_eq!(advance(&before, &mut watched, found), (false, Vec::new()));
    }
}
