use super::Mods;
use crate::ui::button::Btn;
use crate::ui::theme::{self, Theme};
use crate::ui::widgets::label;
use crate::words::put;
use crate::workspace::load_order::{Details, Origin, Side};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
};
use rimstack_core::mods::library::ModId;
use rimstack_core::say;
use std::collections::{HashMap, HashSet, VecDeque};

pub(super) struct Review {
    remaining: VecDeque<ModId>,
    total: usize,
    details: Option<Details>,
}

impl Review {
    pub(super) fn remap(&mut self, same: &HashMap<ModId, ModId>) {
        let before = self.remaining.len();
        self.remaining.retain_mut(|id| {
            let Some(now) = same.get(id) else {
                return false;
            };
            *id = *now;
            true
        });
        self.total -= before - self.remaining.len();
    }
}

impl Mods {
    pub(crate) fn start_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.list.read(cx);
        if list.rescanning || list.order.previewing() || self.comparing.is_some() {
            return;
        }
        let mut seen = HashSet::new();
        let remaining: VecDeque<_> = [Side::Active, Side::Inactive]
            .into_iter()
            .flat_map(|side| self.shown(side).rows.iter())
            .filter(|row| row.source != Origin::Game)
            .filter_map(|row| row.mod_id)
            .filter(|id| seen.insert(*id))
            .collect();
        let details = self.review_details(remaining.front().copied(), cx);
        self.review = Some(Review {
            total: remaining.len(),
            remaining,
            details,
        });
        self.focus_wanted = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn review_details(&self, id: Option<ModId>, cx: &mut Context<Self>) -> Option<Details> {
        let app = crate::ui::app(cx);
        id.map(|id| self.list.update(cx, |list, _| list.order.details(&app, id)))
    }

    pub(super) fn refresh_review(&mut self, cx: &mut Context<Self>) {
        if let Some(mut review) = self.review.take() {
            review.details = self.review_details(review.remaining.front().copied(), cx);
            self.review = Some(review);
        }
    }

    fn review_next(&mut self, active: bool, cx: &mut Context<Self>) {
        let Some(mut review) = self.review.take() else {
            return;
        };
        if let Some(id) = review.remaining.pop_front() {
            let app = crate::ui::app(cx);
            if !self
                .list
                .read(cx)
                .order
                .unsubscribing_mods(&app)
                .contains(&id)
            {
                self.toggle_mod(Side::of(!active), id, cx);
            }
            review.details = self.review_details(review.remaining.front().copied(), cx);
        }
        self.review = Some(review);
        cx.notify();
    }

    fn end_review(&mut self, cx: &mut Context<Self>) {
        self.review = None;
        self.focus_wanted = true;
        cx.notify();
    }

    pub(super) fn review_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.end_review(cx),
            "left" | "right" if !event.is_held => {
                self.review_next(event.keystroke.key == "right", cx);
            }
            "left" | "right" => {}
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(super) fn review_screen(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let review = self.review.as_ref().unwrap();
        let current = review.remaining.front().copied();
        let active = current.is_some_and(|id| {
            self.list
                .read(cx)
                .order
                .list(Side::Active)
                .position_of(id)
                .is_some()
        });
        let c = &theme.colours;
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .items_center()
            .p(theme::GAP_WIDE)
            .gap(theme::GAP)
            .child(
                div()
                    .flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(label(
                        theme,
                        theme.heading(),
                        c.ink,
                        put(&say!("Review mods")),
                    ))
                    .child(
                        Btn::new("review-exit", put(&say!("Done")))
                            .tip(put(&say!("Exit review (Esc)")))
                            .on_click(cx.listener(|mods, _, _, cx| mods.end_review(cx))),
                    ),
            )
            .when_some(review.details.as_ref(), |d, details| {
                let at = review.total - review.remaining.len() + 1;
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .max_w(theme.sized(640.))
                        .min_h_0()
                        .gap(theme::GAP)
                        .p(theme::GAP_WIDE)
                        .bg(c.bar)
                        .rounded(theme::GAP_SMALL)
                        .child(label(
                            theme,
                            theme.small(),
                            c.ink2,
                            put(&say!("{} of {}", at, review.total)),
                        ))
                        .child(
                            label(theme, theme.heading(), c.ink, details.name.clone())
                                .whitespace_normal(),
                        )
                        .child(label(theme, theme.body(), c.ink2, details.author.clone()))
                        .child(label(
                            theme,
                            theme.body(),
                            c.ink2,
                            if active {
                                put(&say!("Active"))
                            } else {
                                put(&say!("Inactive"))
                            },
                        ))
                        .child(
                            div()
                                .id("review-description")
                                .min_h_0()
                                .overflow_y_scroll()
                                .child(
                                    label(theme, theme.body(), c.ink, details.description.clone())
                                        .whitespace_normal(),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .gap(theme::GAP)
                                .child(
                                    Btn::new("review-left", put(&say!("← Deactivate"))).on_click(
                                        cx.listener(|mods, _, _, cx| mods.review_next(false, cx)),
                                    ),
                                )
                                .child(
                                    Btn::new("review-right", put(&say!("Activate →")))
                                        .primary()
                                        .on_click(
                                            cx.listener(|mods, _, _, cx| {
                                                mods.review_next(true, cx)
                                            }),
                                        ),
                                ),
                        ),
                )
            })
            .when(current.is_none(), |d| {
                let message = if review.total == 0 {
                    say!("No mods to review in the current view")
                } else {
                    say!("Review complete")
                };
                d.child(label(theme, theme.body(), c.ink, put(&message)))
            })
            .into_any_element()
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use crate::ui::mods::edit_tests::opened_with;
    use crate::workspace::load_order::Side;
    use gpui::{KeyDownEvent, Keystroke, PlatformInput};

    #[test]
    fn review_arrows_change_one_mod_at_a_time_and_escape_exits() {
        let (_tmp, mut cx, mods) = opened_with(|_| {});
        let window = cx.update(|cx| cx.windows()[0]);
        let (first, second) = cx
            .update_window(window, |_, window, cx| {
                mods.update(cx, |mods, cx| {
                    mods.start_review(window, cx);
                    let list = mods.list.read(cx);
                    let review = mods.review.as_mut().unwrap();
                    let first = review.remaining[0];
                    assert!(list.order.list(Side::Active).position_of(first).is_some());
                    let second = review
                        .remaining
                        .iter()
                        .copied()
                        .find(|id| list.order.list(Side::Inactive).position_of(*id).is_some())
                        .unwrap();
                    review.remaining = [first, second].into();
                    review.total = 2;
                    (first, second)
                })
            })
            .unwrap();
        let key = |cx: &mut gpui::HeadlessAppContext, key, is_held| {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.dispatch_event(
                    PlatformInput::KeyDown(KeyDownEvent {
                        keystroke: Keystroke::parse(key).unwrap(),
                        is_held,
                        prefer_character_input: false,
                    }),
                    cx,
                );
            })
            .unwrap();
        };
        key(&mut cx, "left", false);
        key(&mut cx, "right", true);
        cx.update(|cx| {
            let mods = mods.read(cx);
            let list = &mods.list.read(cx).order;
            assert!(list.list(Side::Inactive).position_of(first).is_some());
            assert!(list.list(Side::Inactive).position_of(second).is_some());
            assert_eq!(
                mods.review.as_ref().unwrap().remaining.front(),
                Some(&second)
            );
        });
        key(&mut cx, "right", false);
        cx.update(|cx| {
            let mods = mods.read(cx);
            assert!(
                mods.list
                    .read(cx)
                    .order
                    .list(Side::Active)
                    .position_of(second)
                    .is_some()
            );
            assert!(mods.review.as_ref().unwrap().remaining.is_empty());
        });
        let action = |cx: &mut gpui::HeadlessAppContext, action: Box<dyn gpui::Action>| {
            cx.update_window(window, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.dispatch_action(action, cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        action(&mut cx, Box::new(crate::ui::mods::Undo));
        cx.update(|cx| {
            let mods = mods.read(cx);
            assert!(
                mods.list
                    .read(cx)
                    .order
                    .list(Side::Inactive)
                    .position_of(second)
                    .is_some()
            );
        });
        action(&mut cx, Box::new(crate::ui::mods::Redo));
        cx.update(|cx| {
            let mods = mods.read(cx);
            assert!(
                mods.list
                    .read(cx)
                    .order
                    .list(Side::Active)
                    .position_of(second)
                    .is_some()
            );
        });
        key(&mut cx, "escape", false);
        cx.update(|cx| assert!(mods.read(cx).review.is_none()));
    }
}
