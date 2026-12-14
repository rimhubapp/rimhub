use super::super::Mods;
use super::super::chosen::DetailsView;
use crate::ui::button::Btn;
use crate::ui::card::group_title;
use crate::ui::theme::{self, Theme};
use crate::ui::widgets::{TextSized, btn_width, elide_middle, label, with_alpha};
use crate::words::{count, put};
use crate::workspace::textures::Comparison;
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, Window, div,
};
use rimstack_core::{say, say_n};

impl DetailsView {
    pub(in crate::ui::mods) fn compare_summary(
        &self,
        theme: &Theme,
        comparison: &Comparison,
        inner: Pixels,
        window: &Window,
    ) -> AnyElement {
        let Some(later) = &comparison.later else {
            return self.game_summary(theme, comparison);
        };
        let c = &theme.colours;
        let keep_all = |name: &str| {
            let room = inner
                - btn_width(
                    window,
                    theme,
                    &put(&say!("Keep all from {}", "")),
                    false,
                    false,
                );
            put(&say!(
                "Keep all from {}",
                elide_middle(window, theme, name, theme.small(), room)
            ))
        };
        let (earlier, later) = (comparison.earlier.name.clone(), later.name.clone());
        let tally = [
            (
                put(&say!("{} kept", later.clone())),
                (comparison.total - comparison.kept_earlier).to_string(),
            ),
            (
                put(&say!("{} kept", earlier.clone())),
                comparison.kept_earlier.to_string(),
            ),
            (
                put(&say!("Chosen by hand")),
                put(&say!("{} of {}", comparison.yours, comparison.total)),
            ),
        ];
        let rows = tally
            .into_iter()
            .map(|(name, value)| tallied(theme, name, value));
        let total = comparison.total;
        div()
            .flex()
            .flex_col()
            .child(label(theme, theme.heading(), c.ink, put(&say!("Shared textures"))).font_weight(theme.semibold))
            .child(div().pt(theme::GAP_HAIR).sized_text(theme, theme.body()).text_color(c.ink2).child(put(&say!("{} and {}", earlier.clone(), later.clone()))))
            .child(group_title(theme, put(&say!("So far"))))
            .children(rows)
            .child(group_title(theme, put(&say!("All at once"))))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(theme::GAP_SMALL)
                    .child(Btn::new("keep-all-later", keep_all(&later)).on_click(self.on_mods(|mods, cx| mods.keep_all_compared(false, cx))))
                    .child(
                        Btn::new("keep-all-earlier", keep_all(&earlier))
                            .tip(put(&say_n!(total, "Sets aside {} file in {} by renaming it; Undo renames it back.", "Sets aside {} files in {} by renaming them; Undo renames them back.", later.clone())))
                            .on_click(self.on_mods(|mods, cx| mods.keep_all_compared(true, cx))),
                    ),
            )
            .child(group_title(theme, put(&say!("Default"))))
            .child(crate::ui::tip::tipped(
                div().id("compare-default").sized_text(theme, theme.body()).text_color(c.ink).child(put(&say!("{} wins: it loads later.", later))),
                put(&say!("Choosing against the load order sets the losing file aside: it is renamed inside its mod, with .rimstack-hidden added, so the game skips it. Nothing is deleted; choosing the other version renames it back. Steam restores renamed files when it updates a mod.")).into(),
            ))
            .into_any_element()
    }

    fn game_summary(&self, theme: &Theme, comparison: &Comparison) -> AnyElement {
        let c = &theme.colours;
        let mods = comparison.mods.iter().enumerate();
        let mods = mods.map(|(at, (name, textures))| {
            let filter = name.clone();
            tallied(theme, name.clone(), count(*textures))
                .id(("compare-mod", at))
                .rounded(theme::CORNER)
                .cursor_pointer()
                .hover(|d| d.bg(with_alpha(c.hover, 0.04)))
                .on_click(self.on_mods(move |mods, cx| mods.compared_named(&filter, cx)))
        });
        div()
            .flex()
            .flex_col()
            .child(
                label(theme, theme.heading(), c.ink, put(&say!("Vanilla textures")))
                    .font_weight(theme.semibold),
            )
            .child(
                div()
                    .pt(theme::GAP_HAIR)
                    .sized_text(theme, theme.body())
                    .text_color(c.ink2)
                    .child(put(&say!(
                        "Vanilla textures replaced by your active mods. Keeping a vanilla one sets aside every mod's version of it."
                    ))),
            )
            .child(group_title(theme, put(&say!("So far"))))
            .child(tallied(
                theme,
                put(&say!("{} kept", comparison.earlier.name.clone())),
                put(&say!("{} of {}", comparison.kept_earlier, comparison.total)),
            ))
            .child(group_title(theme, put(&say!("Mods"))))
            .children(mods)
            .into_any_element()
    }
}

fn tallied(theme: &Theme, name: String, value: String) -> gpui::Div {
    let c = &theme.colours;
    div()
        .flex()
        .items_center()
        .gap(theme::GAP_SMALL)
        .h(theme.sized(24.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .sized_text(theme, theme.body())
                .text_color(c.ink)
                .child(name),
        )
        .child(label(theme, theme.body(), c.ink2, value))
}

impl Mods {
    /// The comparison's list narrowed to one mod's, or let whole again at a second press.
    pub(in crate::ui::mods) fn compared_named(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(view) = self.comparing.clone() else {
            return;
        };
        let filter = view.read(cx).filter.clone();
        filter.update(cx, |filter, cx| {
            let same = filter.text() == name;
            filter.set_text(if same { "" } else { name }, cx);
        });
    }

    pub(in crate::ui::mods) fn keep_all_compared(&mut self, earlier: bool, cx: &mut Context<Self>) {
        if let Some(view) = self.comparing.clone() {
            view.update(cx, |view, cx| view.keep_all(earlier, cx));
        }
    }
}
