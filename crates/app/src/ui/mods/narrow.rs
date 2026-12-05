use super::Mods;
use crate::ui::menu::{self, Entry};
use crate::words::put;
use gpui::{Bounds, Context, Pixels, Window};
use rimstack_core::{say, say_n};

/// The years the menu offers for `older:`.
const YEARS: [usize; 3] = [1, 2, 3];

const OUTDATED: &str = "is:outdated";
const WORKSHOP: &str = "is:workshop";
const LOCAL: &str = "is:local";

fn bare(term: &str) -> &str {
    term.strip_prefix('!').unwrap_or(term)
}

fn clash(a: &str, b: &str) -> bool {
    let older = |term: &str| bare(term).starts_with("older:");
    let source = |term: &str| [WORKSHOP, LOCAL].contains(&term);
    bare(a) == bare(b) || older(a) && older(b) || source(a) && source(b)
}

/// `text` with `term` switched: one that is on goes off; one that is off comes on and sends
/// away what it excludes, the same term shown and hidden, another number of years, the other
/// source.
pub(super) fn toggled(text: &str, term: &str) -> String {
    let terms = text.split_whitespace();
    if terms.clone().any(|on| on == term) {
        return terms.filter(|on| *on != term).collect::<Vec<_>>().join(" ");
    }
    let mut kept: Vec<&str> = terms.filter(|on| !clash(on, term)).collect();
    kept.push(term);
    kept.join(" ")
}

pub(super) fn is_on(text: &str, term: &str) -> bool {
    text.split_whitespace().any(|on| on == term)
}

pub(super) fn count_on(text: &str) -> usize {
    text.split_whitespace().count()
}

impl Mods {
    pub(super) fn inactive_filter_menu(
        &self,
        below: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.view.inactive_filter.clone();
        let version = self.list.read(cx).game_version();
        let me = cx.entity().downgrade();
        let item = |said: String, term: String| {
            let (me, on) = (me.clone(), is_on(&text, &term));
            let run = {
                let (text, term) = (text.clone(), term.clone());
                move |_: &mut Window, cx: &mut gpui::App| {
                    let next = toggled(&text, &term);
                    let _ = me.update(cx, |mods, cx| mods.set_inactive_filter(&next, cx));
                }
            };
            Entry::from(Entry::item(said, run).icon(if on { "check" } else { "" }))
        };
        let years = |sign: &str| {
            YEARS.map(|years| {
                let said = say_n!(
                    years,
                    "Not updated in {} year",
                    "Not updated in {} years",
                    years
                );
                item(put(&said), format!("{sign}older:{years}"))
            })
        };
        let outdated = |sign: &str| {
            let said = put(&say!("Not made for {}", version));
            (!version.is_empty()).then(|| item(said, format!("{sign}{OUTDATED}")))
        };
        let mut entries = vec![Entry::Title(put(&say!("Show only")).into())];
        entries.extend(outdated(""));
        entries.extend(years(""));
        entries.push(item(
            put(&say!("Possible duplicates by name")),
            "is:name-duplicate".into(),
        ));
        entries.push(item(put(&say!("From the Workshop")), WORKSHOP.into()));
        entries.push(item(put(&say!("In the game's Mods folder")), LOCAL.into()));
        entries.push(Entry::Title(put(&say!("Hide")).into()));
        entries.extend(outdated("!"));
        entries.extend(years("!"));
        entries.push(Entry::Line);
        let clear = {
            let me = me.clone();
            Entry::item(put(&say!("Clear filters")), move |_, cx| {
                let _ = me.update(cx, |mods, cx| mods.set_inactive_filter("", cx));
            })
            .off(text.is_empty())
        };
        entries.push(clear.into());
        menu::open_buttons_under_end(below, None, entries, window, cx);
    }

    /// Narrows the inactive list alone, and keeps it.
    pub(super) fn set_inactive_filter(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.keep_view(|view| view.inactive_filter = text.clone(), cx);
        self.edit_list(cx, |list, _| list.order.set_inactive_filter(&text));
        self.show(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{count_on, is_on, toggled};

    #[test]
    fn a_term_comes_on_and_goes_off_again() {
        assert_eq!(toggled("", "is:outdated"), "is:outdated");
        assert_eq!(
            toggled("is:outdated", "is:workshop"),
            "is:outdated is:workshop"
        );
        assert_eq!(
            toggled("is:outdated is:workshop", "is:outdated"),
            "is:workshop"
        );
        assert_eq!(toggled("is:workshop", "is:workshop"), "");
    }

    #[test]
    fn the_same_term_shown_and_hidden_excludes_itself() {
        assert_eq!(toggled("is:outdated", "!is:outdated"), "!is:outdated");
        assert_eq!(
            toggled("!is:outdated is:workshop", "is:outdated"),
            "is:workshop is:outdated"
        );
    }

    #[test]
    fn only_one_number_of_years_holds_shown_or_hidden() {
        assert_eq!(toggled("older:1", "older:2"), "older:2");
        assert_eq!(
            toggled("older:1 is:outdated", "!older:3"),
            "is:outdated !older:3"
        );
        assert_eq!(toggled("!older:3", "older:3"), "older:3");
    }

    #[test]
    fn the_workshop_and_the_mods_folder_exclude_one_another() {
        assert_eq!(
            toggled("is:workshop older:2", "is:local"),
            "older:2 is:local"
        );
        assert_eq!(toggled("is:local", "is:workshop"), "is:workshop");
    }

    #[test]
    fn what_is_on_is_found_and_counted() {
        let text = "is:outdated  !older:2";
        assert!(is_on(text, "!older:2") && !is_on(text, "older:2"));
        assert_eq!((count_on(text), count_on("")), (2, 0));
    }
}
