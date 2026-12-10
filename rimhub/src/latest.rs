//! The Details card reads its notes from the Hub.
use crate::app::{Action, App};
use crate::hub::Item;
use rimstack_core::rimworld::id::fold;

pub fn notes(app: &App, uid: u32) -> impl Iterator<Item = &Item> {
    let package = app.mods.get(uid).map(|m| fold(&m.id));
    app.hub
        .shown()
        .filter(move |item| item.mod_key == package && package.is_some())
        .take(4)
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    let Action::LatestFetch { name } = action else {
        unreachable!()
    };
    app.run(&Action::HubRefresh {
        name: Some(name.clone()),
    })
}
