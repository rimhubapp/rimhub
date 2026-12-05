use super::Mods;
use crate::ui::button::Btn;
use crate::ui::theme::{self, Theme};
use crate::ui::widgets::label;
use crate::words::put;
use crate::workspace::load_order::{Details, Origin, Side};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    StatefulInteractiveElement, Styled, StyledImage, Window, div, prelude::FluentBuilder,
};
use rimstack_core::mods::library::ModId;
use rimstack_core::say;
use std::collections::{HashMap, HashSet, VecDeque};

pub(super) struct Review {
    remaining: VecDeque<ModId>,
    total: usize,
    details: Option<Details>,
    workshop_id: Option<String>,
    images: Vec<std::path::PathBuf>,
    image_index: usize,
    pictures: crate::ui::pictures::Pictures,
    workshop_updated: Option<u64>,
    workshop_description: Option<String>,
    previewing: crate::jobs::Lane,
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
        if self.begin_review(cx) {
            self.focus_wanted = false;
            window.focus(&self.focus, cx);
        }
    }

    /// The review opens on the inactive mods shown; false when it cannot open now.
    pub(crate) fn begin_review(&mut self, cx: &mut Context<Self>) -> bool {
        let list = self.list.read(cx);
        if list.rescanning || list.order.previewing() || self.comparing.is_some() {
            return false;
        }
        let mut seen = HashSet::new();
        let remaining: VecDeque<_> = self
            .shown(Side::Inactive)
            .rows
            .iter()
            .filter(|row| row.source != Origin::Game)
            .filter_map(|row| row.mod_id)
            .filter(|id| seen.insert(*id))
            .collect();
        let details = self.review_details(remaining.front().copied(), cx);
        self.review = Some(Review {
            total: remaining.len(),
            remaining,
            details,
            workshop_id: None,
            images: Vec::new(),
            image_index: 0,
            pictures: Default::default(),
            workshop_updated: None,
            workshop_description: None,
            previewing: Default::default(),
        });
        self.review_previews(cx);
        cx.notify();
        true
    }

    fn review_previews(&mut self, cx: &mut Context<Self>) {
        let Some(review) = self.review.as_mut() else {
            return;
        };
        let app = crate::ui::app(cx);
        let id = review.remaining.front().and_then(|id| app.workshop_id(*id));
        if id == review.workshop_id {
            return;
        }
        review.workshop_id = id.clone();
        review.images.clear();
        review.image_index = 0;
        review.workshop_updated = None;
        review.workshop_description = None;
        let Some(id) = id else {
            review.previewing.cancel();
            return;
        };
        review.previewing.run(
            "mod swipe previews",
            cx,
            move |turn| {
                use rimstack_core::base::markup::Piece;
                let shown = app.browse_details(&id)?;
                if !turn.current() {
                    return None;
                }
                let mut urls = HashSet::new();
                let urls = std::iter::once(shown.preview_url.clone())
                    .chain(shown.screenshot_urls.iter().cloned())
                    .chain(shown.picture_urls())
                    .filter(|url| !url.is_empty() && urls.insert(url.clone()))
                    .take(12)
                    .collect::<Vec<_>>();
                let images = app
                    .browse_images(&urls)
                    .into_iter()
                    .filter_map(|(_, path)| path)
                    .collect();
                let description = shown
                    .pieces
                    .iter()
                    .filter_map(|piece| match piece {
                        Piece::Text(blocks) => Some(blocks.iter()),
                        Piece::Image(_) => None,
                    })
                    .flatten()
                    .map(|block| block.text())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                Some((images, shown.updated, description))
            },
            |mods, result, cx| {
                if let (Some(review), Some((images, updated, description))) =
                    (mods.review.as_mut(), result)
                {
                    review.images = images;
                    review.workshop_updated = (updated > 0).then_some(updated);
                    review.workshop_description = (!description.is_empty()).then_some(description);
                    cx.notify();
                }
            },
        );
    }

    fn advance_review(&mut self, cx: &mut Context<Self>) {
        if let Some(review) = self.review.as_mut() {
            review.remaining.pop_front();
        }
        self.refresh_review(cx);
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
            self.review_previews(cx);
        }
    }

    fn review_next(&mut self, add: bool, cx: &mut Context<Self>) {
        let Some(review) = self.review.take() else {
            return;
        };
        if let Some(&id) = review.remaining.front().filter(|_| add) {
            let app = crate::ui::app(cx);
            if !self
                .list
                .read(cx)
                .order
                .unsubscribing_mods(&app)
                .contains(&id)
            {
                self.toggle_mod(Side::Inactive, id, cx);
            }
        }
        self.review = Some(review);
        self.advance_review(cx);
    }

    fn step_review_image(&mut self, next: bool, cx: &mut Context<Self>) {
        let Some(review) = self.review.as_mut().filter(|r| r.images.len() > 1) else {
            return;
        };
        let count = review.images.len();
        let step = if next { 1 } else { count - 1 };
        review.image_index = (review.image_index + step) % count;
        cx.notify();
    }

    fn end_review(&mut self, cx: &mut Context<Self>) {
        if let Some(review) = self.review.take() {
            review.previewing.cancel();
            review.pictures.of("", cx);
        }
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
                        put(&say!("Mod Swipe")),
                    ))
                    .child(
                        Btn::new("review-exit", put(&say!("Done")))
                            .tip(put(&say!("Exit review (Esc)")))
                            .on_click(cx.listener(|mods, _, _, cx| mods.end_review(cx))),
                    ),
            )
            .when_some(review.details.as_ref(), |d, details| {
                let pictures = review.pictures.of(&details.path, cx);
                let at = review.total - review.remaining.len() + 1;
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .max_w(theme.sized(760.))
                        .flex_1()
                        .min_h_0()
                        .gap(theme::GAP)
                        .p(theme::GAP_WIDE)
                        .bg(c.bar)
                        .rounded(theme::GAP_SMALL)
                        .child(
                            div()
                                .id(("review-description", at))
                                .flex()
                                .flex_col()
                                .gap(theme::GAP)
                                .min_h_0()
                                .flex_1()
                                .overflow_y_scroll()
                                .child(label(
                                    theme,
                                    theme.small(),
                                    c.ink2,
                                    put(&say!("{} of {}", at, review.total)),
                                ))
                                .child(
                                    label(theme, theme.display(), c.ink, details.name.clone())
                                        .whitespace_normal(),
                                )
                                .when(!details.author.is_empty(), |d| {
                                    d.child(label(
                                        theme,
                                        theme.body(),
                                        c.ink2,
                                        details.author.clone(),
                                    ))
                                })
                                .when_some(
                                    review.images.get(review.image_index).cloned().or_else(|| {
                                        details.preview.as_ref().map(std::path::PathBuf::from)
                                    }),
                                    |d, path| {
                                        d.child(
                                            div()
                                                .w_full()
                                                .h(theme.sized(260.))
                                                .flex_none()
                                                .rounded(theme::CORNER)
                                                .overflow_hidden()
                                                .bg(c.well)
                                                .child(
                                                    pictures
                                                        .img(path)
                                                        .size_full()
                                                        .object_fit(gpui::ObjectFit::Contain),
                                                ),
                                        )
                                    },
                                )
                                .when(review.images.len() > 1, |d| {
                                    let count = review.images.len();
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .gap(theme::GAP)
                                            .child(
                                                Btn::new("review-photo-back", put(&say!("Back")))
                                                    .on_click(cx.listener(|mods, _, _, cx| {
                                                        mods.step_review_image(false, cx);
                                                    })),
                                            )
                                            .child(label(
                                                theme,
                                                theme.small(),
                                                c.ink2,
                                                put(&say!(
                                                    "{} of {}",
                                                    review.image_index + 1,
                                                    count
                                                )),
                                            ))
                                            .child(
                                                Btn::new("review-photo-next", put(&say!("Next")))
                                                    .on_click(cx.listener(|mods, _, _, cx| {
                                                        mods.step_review_image(true, cx);
                                                    })),
                                            ),
                                    )
                                })
                                .child(
                                    label(
                                        theme,
                                        theme.body(),
                                        c.ink,
                                        review
                                            .workshop_description
                                            .as_ref()
                                            .unwrap_or(&details.description)
                                            .clone(),
                                    )
                                    .whitespace_normal(),
                                )
                                .when(!details.game_versions.is_empty(), |d| {
                                    d.child(label(
                                        theme,
                                        theme.small(),
                                        c.ink2,
                                        put(&say!(
                                            "Supported RimWorld versions: {}",
                                            details.game_versions
                                        )),
                                    ))
                                })
                                .when(!details.version.is_empty(), |d| {
                                    d.child(label(
                                        theme,
                                        theme.small(),
                                        c.ink2,
                                        put(&say!("Mod version: {}", details.version)),
                                    ))
                                })
                                .when_some(
                                    review.workshop_updated.or(details.updated).and_then(|t| {
                                        chrono::DateTime::from_timestamp(t.try_into().ok()?, 0)
                                    }),
                                    |d, time| {
                                        d.child(label(
                                            theme,
                                            theme.small(),
                                            c.ink2,
                                            put(&say!(
                                                "Updated: {}",
                                                time.with_timezone(&chrono::Local)
                                                    .format("%Y-%m-%d")
                                                    .to_string()
                                            )),
                                        ))
                                    },
                                )
                                .when(!details.possible_duplicates.is_empty(), |d| {
                                    d.child(label(
                                        theme,
                                        theme.small(),
                                        c.warn,
                                        put(&say!("Possible duplicates by name")),
                                    ))
                                    .children(
                                        details.possible_duplicates.iter().map(|duplicate| {
                                            label(theme, theme.small(), c.ink, put(duplicate))
                                                .whitespace_normal()
                                        }),
                                    )
                                })
                                .when(!details.requires.is_empty(), |d| {
                                    d.child(label(
                                        theme,
                                        theme.small(),
                                        c.ink2,
                                        put(&say!(
                                            "Requires: {}",
                                            details
                                                .requires
                                                .iter()
                                                .map(|required| required.name.as_str())
                                                .collect::<Vec<_>>()
                                                .join(", ")
                                        )),
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .flex_wrap()
                                .gap(theme::GAP)
                                .when_some(review.workshop_id.clone(), |d, id| {
                                    let page = crate::ui::workshop_page(&id);
                                    let watching = crate::ui::mod_watch::contains(&id, cx);
                                    let updated = review.workshop_updated.unwrap_or(0);
                                    d.child(
                                        Btn::new("review-workshop", put(&say!("Workshop")))
                                            .on_click(move |_, _, cx| cx.open_url(&page)),
                                    )
                                    .child(
                                        Btn::new(
                                            "review-watch",
                                            put(&if watching {
                                                say!("Stop watching updates")
                                            } else {
                                                say!("Watch for updates")
                                            }),
                                        )
                                        .on_click(
                                            cx.listener(move |_, _, _, cx| {
                                                crate::ui::mod_watch::toggle(&id, updated, cx);
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        Btn::new("review-unsubscribe", put(&say!("Unsubscribe")))
                                            .on_click(cx.listener(|mods, _, window, cx| {
                                                if let Some(id) = mods
                                                    .review
                                                    .as_ref()
                                                    .and_then(|r| r.remaining.front())
                                                    .copied()
                                                {
                                                    mods.ask_unsubscribe(id, window, cx);
                                                }
                                            })),
                                    )
                                })
                                .child(Btn::new("review-left", put(&say!("← Skip"))).on_click(
                                    cx.listener(|mods, _, _, cx| mods.review_next(false, cx)),
                                ))
                                .child(
                                    Btn::new("review-right", put(&say!("Add to active list →")))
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
                    say!("No inactive mods to review in the current view")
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
                    assert!(
                        review.remaining.iter().all(|id| {
                            list.order.list(Side::Inactive).position_of(*id).is_some()
                        })
                    );
                    let first = review.remaining[0];
                    let second = review.remaining[1];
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
        cx.update(|cx| assert!(!crate::ui::app(cx).session().is_dirty()));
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
