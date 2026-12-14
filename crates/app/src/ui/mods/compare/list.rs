use super::*;

impl CompareView {
    pub(super) fn list(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (shown, laid) = (self.listed.clone(), self.rows.clone());
        let chosen_row = self.chosen_row();
        let (chosen, me, drawn) = (self.chosen, cx.entity().downgrade(), theme.clone());
        let row = Self::row_height(theme);
        let list = rows(
            "compare-rows",
            self.scroll.clone(),
            self.tops(theme),
            row,
            cx.entity_id(),
            move |range, list_width, _, _| {
                let theme = &drawn;
                let c = &theme.colours;
                range
                    .filter_map(|row_at| {
                        let (at, depth) = match laid.get(row_at)? {
                            Row::Texture { at, depth } => (*at, *depth),
                            folder => {
                                let current = chosen_row == Some(row_at);
                                return folder_row(theme, folder, row_at, current, list_width, &me);
                            }
                        };
                        let texture = shown.get(at)?;
                        let left = match depth {
                            0 => theme::GAP_WIDE,
                            _ => theme::GAP_LARGE * depth as f32 + theme.icon() + theme::GAP_TINY,
                        };
                        let current = at == chosen;
                        let (me, asked, of) = (me.clone(), me.clone(), texture.clone());
                        Some(
                            div()
                                .id(("compare-texture", at))
                                .relative()
                                .w(list_width)
                                .h(row)
                                .cursor_pointer()
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(theme::GAP_SMALL)
                                        .right(theme::GAP_SMALL)
                                        .rounded(theme::CORNER)
                                        .when(current, |d| d.bg(c.chosen))
                                        .when(!current, |d| {
                                            d.hover(|d| d.bg(with_alpha(c.hover, 0.04)))
                                        }),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .left(left)
                                        .right(theme::GAP_WIDE + theme::GAP_HAIR)
                                        .top_0()
                                        .bottom_0()
                                        .flex()
                                        .flex_col()
                                        .justify_center()
                                        .child(
                                            div()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_ellipsis_start()
                                                .sized_text(theme, theme.body())
                                                .text_color(if current {
                                                    c.on_selected
                                                } else {
                                                    c.ink
                                                })
                                                .child(texture.file.clone()),
                                        )
                                        .child(
                                            div()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_ellipsis()
                                                .sized_text(theme, theme.small())
                                                .text_color(if current {
                                                    c.on_selected_dim
                                                } else {
                                                    c.ink3
                                                })
                                                .child(put(&texture.used)),
                                        ),
                                )
                                .on_click(move |_, window, cx| {
                                    let _ = me.update(cx, |view, cx| {
                                        view.chosen = at;
                                        view.difference = None;
                                        window.focus(&view.focus, cx);
                                        cx.notify();
                                    });
                                })
                                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                                    let _ = asked.update(cx, |view, cx| {
                                        view.chosen = at;
                                        view.difference = None;
                                        view.open_menu(&of, None, event.position, window, cx);
                                        cx.notify();
                                    });
                                })
                                .into_any_element(),
                        )
                    })
                    .collect()
            },
        );
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(list)
            .child(bar(theme, self.scroll.clone(), cx.entity_id()))
            .into_any_element()
    }

    pub(super) fn side(
        &self,
        theme: &Theme,
        texture: &Shared,
        earlier: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &theme.colours;
        let kept = texture.keeps_earlier == earlier;
        let name = self.side_name(texture, earlier);
        let file = if earlier {
            self.earlier_file(texture)
        } else {
            texture.later_shown.clone()
        };
        let found = self.pixels_of(&file);
        let place = match earlier {
            true => self.places.0,
            false => self.places.1,
        };
        let facts: Vec<String> = [
            found.map(|(w, h)| format!("{w} × {h}")),
            Some(kilobytes(if earlier {
                texture.earlier_bytes
            } else {
                texture.later_bytes
            })),
            (place > 0).then(|| put(&say!("loads {}", ordinal(place)))),
        ]
        .into_iter()
        .flatten()
        .collect();
        let peak = self.opacity_of(&file).map(|opacity| opacity.peak);
        let peak = peak.filter(|_| self.is_faint(texture));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(theme::GAP)
            .child(self.picture(
                theme,
                if earlier {
                    "compare-earlier"
                } else {
                    "compare-later"
                },
                file,
                kept,
                cx,
            ))
            .child(label(theme, theme.body(), c.ink, name).font_weight(theme.semibold))
            .child(label(theme, theme.body(), c.ink2, facts.join(", ")))
            .when_some(peak, |d, peak| {
                let said = put(&say!("{}% max opacity", peak));
                d.child(label(theme, theme.body(), c.ink2, said))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(theme.sized(26.))
                    .when(kept, |d| {
                        d.child(
                            label(theme, theme.body(), c.ok, put(&say!("✓ Kept")))
                                .font_weight(theme.medium),
                        )
                    })
                    .when(!kept, |d| {
                        d.child(
                            Btn::new(
                                ("keep-side", usize::from(earlier)),
                                put(&say!("Keep this one")),
                            )
                            .on_click(cx.listener(move |view, _, _, cx| view.keep(earlier, cx))),
                        )
                    }),
            )
            .into_any_element()
    }
}

fn folder_row(
    theme: &Theme,
    row: &Row,
    at: usize,
    current: bool,
    width: Pixels,
    me: &gpui::WeakEntity<CompareView>,
) -> Option<AnyElement> {
    let Row::Folder {
        path,
        name,
        depth,
        textures,
        open,
    } = row
    else {
        return None;
    };
    let c = &theme.colours;
    let (me, path) = (me.clone(), path.clone());
    let chevron = match open {
        true => "chevron-down",
        false => "chevron-right",
    };
    let row = div()
        .id(("compare-folder", at))
        .relative()
        .w(width)
        .h(theme.row())
        .cursor_pointer()
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(theme::GAP_SMALL)
                .right(theme::GAP_SMALL)
                .rounded(theme::CORNER)
                .when(current, |d| d.bg(c.chosen))
                .when(!current, |d| d.hover(|d| d.bg(with_alpha(c.hover, 0.04)))),
        )
        .child(
            div()
                .absolute()
                .left(theme::GAP_LARGE * (*depth + 1) as f32)
                .right(theme::GAP_WIDE + theme::GAP_HAIR)
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .gap(theme::GAP_TINY)
                .child(icon(chevron, theme.icon(), c.ink2))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .sized_text(theme, theme.body())
                        .font_weight(theme.semibold)
                        .text_color(c.ink)
                        .child(name.clone()),
                )
                .child(label(theme, theme.small(), c.ink2, count(*textures))),
        )
        .on_click(move |_, _, cx| {
            let _ = me.update(cx, |view, cx| view.fold(&path, cx));
        });
    Some(row.into_any_element())
}
