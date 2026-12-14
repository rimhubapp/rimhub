use super::Mods;
use super::edit_tests::opened_with;
use crate::workspace::load_order::Side;
use gpui::{Entity, HeadlessAppContext, Pixels, px};
use rimstack_core::mods::library::ModId;

fn draw(cx: &mut HeadlessAppContext) {
    let window = cx.update(|cx| cx.windows()[0]);
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
}

fn filter(cx: &mut HeadlessAppContext, mods: &Entity<Mods>, text: &str) {
    cx.update(|cx| mods.update(cx, |mods, cx| mods.filter_by(text, cx)));
    draw(cx);
}

fn top(cx: &mut HeadlessAppContext, mods: &Entity<Mods>, side: Side) -> Pixels {
    cx.update(|cx| mods.read(cx).list(side).read(cx).scroll().borrow().top())
}

/// Scrolls `side` so that its list's top is 5 pixels into its mod number `at`, which it gives.
fn scroll_to(cx: &mut HeadlessAppContext, mods: &Entity<Mods>, side: Side, at: usize) -> ModId {
    cx.update(|cx| {
        let list = mods.read(cx).list(side).read(cx);
        let rows = list.shown().rows.iter().enumerate();
        let (row, id) = rows
            .filter_map(|(row, shown)| Some((row, shown.mod_id?)))
            .nth(at)
            .unwrap();
        let top = list.row_top(row) + px(5.);
        list.scroll().borrow_mut().set_top(top);
        assert_eq!(list.scroll().borrow().top(), top, "the list is long enough");
        id
    })
}

const ONE_LEFT: &str = "fixture mod 001";

#[test]
fn clearing_the_filter_returns_each_list_to_where_it_was() {
    let (_tmp, mut cx, mods) = opened_with(|_| {});
    draw(&mut cx);
    let sides = [Side::Active, Side::Inactive];
    for side in sides {
        scroll_to(&mut cx, &mods, side, 4);
    }
    let before = sides.map(|side| top(&mut cx, &mods, side));
    filter(&mut cx, &mods, "fixture");
    filter(&mut cx, &mods, ONE_LEFT);
    assert_eq!(top(&mut cx, &mods, Side::Active), px(0.));
    filter(&mut cx, &mods, "");
    assert_eq!(sides.map(|side| top(&mut cx, &mods, side)), before);
}

#[test]
fn a_list_returns_to_the_next_mod_when_its_own_was_moved_meanwhile() {
    let (_tmp, mut cx, mods) = opened_with(|_| {});
    draw(&mut cx);
    let next = scroll_to(&mut cx, &mods, Side::Active, 5);
    let gone = scroll_to(&mut cx, &mods, Side::Active, 4);
    filter(&mut cx, &mods, ONE_LEFT);
    cx.update(|cx| {
        mods.update(cx, |mods, cx| {
            mods.select(Some(gone), true, cx);
            mods.move_selected(cx);
        })
    });
    draw(&mut cx);
    filter(&mut cx, &mods, "");
    cx.update(|cx| {
        let list = mods.read(cx).list(Side::Active).read(cx);
        assert_eq!(list.shown().rows[list.top_row()].mod_id, Some(next));
    });
}

#[test]
fn a_mod_asked_for_is_shown_though_the_filter_hid_it() {
    let (_tmp, mut cx, mods) = opened_with(|_| {});
    draw(&mut cx);
    let hidden = cx.update(|cx| {
        let rows = &mods.read(cx).list(Side::Active).read(cx).shown().rows;
        rows.iter()
            .rev()
            .filter_map(|row| row.mod_id)
            .nth(1)
            .unwrap()
    });
    filter(&mut cx, &mods, ONE_LEFT);
    cx.update(|cx| mods.update(cx, |mods, cx| mods.show_mod(hidden, cx)));
    draw(&mut cx);
    let list_top = top(&mut cx, &mods, Side::Active);
    assert!(list_top > px(0.), "not back at the top, where it was");
}
