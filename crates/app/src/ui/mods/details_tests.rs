use super::Mods;
use super::compare::CompareView;
use super::edit_tests::opened_with;
use super::notes::Picking;
use crate::workspace::load_order::Side;
use gpui::{Context, Entity, HeadlessAppContext};
use rimstack_core::mods::library::ModId;

fn active_id(mods: &Mods, nth: usize) -> ModId {
    mods.active
        .rows
        .iter()
        .filter(|r| !r.is_header)
        .nth(nth)
        .unwrap()
        .mod_id
        .unwrap()
}

fn chosen(cx: &mut HeadlessAppContext, mods: &Entity<Mods>, nth: usize) -> ModId {
    cx.update(|cx| {
        mods.update(cx, |mods, cx| {
            let id = active_id(mods, nth);
            mods.choose(Side::Active, id, cx);
            id
        })
    })
}

pub(super) fn shared_textures(root: &std::path::Path) {
    for (n, shade) in [("035", 60u8), ("038", 200u8)] {
        let folder = root.join(format!("fx/game/Mods/fixture-{n}/Textures/Things"));
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["Shared", "Wall"] {
            image::RgbaImage::from_pixel(4, 4, image::Rgba([shade, 90, 40, 255]))
                .save(folder.join(format!("{name}.png")))
                .unwrap();
        }
    }
}

#[test]
fn picking_a_mod_while_asked_adds_a_rule_of_your_own() {
    let (_tmp, mut cx, mods) = opened_with(|_| {});
    let id = chosen(&mut cx, &mods, 5);
    cx.update(|cx| {
        mods.update(cx, |mods, cx| {
            mods.start_picking(Some(Picking::After), cx);
            let other = active_id(mods, 9);
            mods.choose(Side::Active, other, cx);
            assert!(
                mods.chosen_reads.picking.is_none(),
                "a pick ends the picking"
            );
            assert_eq!(
                mods.selected_id(cx),
                Some(id),
                "the mod chosen stays chosen"
            );
            let rules = &mods.details.as_ref().unwrap().your_rules;
            assert_eq!(rules.len(), 1);
            assert_eq!((rules[0].first, rules[0].then), (other, id));
        })
    });
}

#[test]
fn tags_and_a_note_typed_are_kept_for_the_mod_they_were_typed_for() {
    let (_tmp, mut cx, mods) = opened_with(|_| {});
    chosen(&mut cx, &mods, 4);
    cx.update(|cx| {
        mods.update(cx, |mods, cx| {
            mods.draft_note("worn, kept".into(), "First line\nsecond".into(), cx);
            mods.keep_drafts(cx);
            let details = mods.details.as_ref().unwrap();
            assert_eq!(details.tags, "worn, kept");
            assert_eq!(details.note, "First line\nsecond");
            assert!(mods.chosen_reads.notes_saved);
            mods.chosen_reads.notes_saved = false;
            mods.keep_drafts(cx);
            assert!(
                !mods.chosen_reads.notes_saved,
                "nothing waiting is not said saved"
            );
        })
    });
}

#[test]
fn keeping_all_textures_from_the_earlier_mod_sets_the_later_ones_aside() {
    let (_tmp, mut cx, mods) = opened_with(shared_textures);
    cx.update(|cx| mods.update(cx, |mods, cx| mods.compare_first(cx)));
    let view = cx
        .update(|cx| mods.read(cx).comparing.clone())
        .expect("a comparison is shown");
    let comparison = cx.update(|cx| view.read(cx).comparison()).unwrap();
    assert_eq!((comparison.total, comparison.kept_earlier), (2, 0));
    cx.update(|cx| mods.update(cx, |mods, cx| mods.keep_all_compared(true, cx)));
    cx.run_until_parked();
    let comparison = cx.update(|cx| view.read(cx).comparison()).unwrap();
    assert_eq!(comparison.kept_earlier, 2);
    let told = cx.update(|cx| mods.read(cx).compared.clone()).unwrap();
    assert_eq!(told.kept_earlier, 2, "the details tell what was kept");
    cx.update(|cx| mods.update(cx, |mods, cx| mods.close_compare(cx)));
    assert!(cx.update(|cx| mods.read(cx).comparing.is_none()));
}

#[test]
fn keys_typed_in_the_filter_of_a_comparison_keep_no_texture() {
    let (_tmp, mut cx, mods) = opened_with(shared_textures);
    cx.update(|cx| mods.update(cx, |mods, cx| mods.compare_first(cx)));
    let view = cx.update(|cx| mods.read(cx).comparing.clone()).unwrap();
    let window = cx.update(|cx| cx.windows()[0]);
    use gpui::Focusable;
    cx.update_window(window, |_, window, cx| {
        let field = view.read(cx).filter.clone();
        window.focus(&field.focus_handle(cx), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.dispatch_keystroke(gpui::Keystroke::parse("2").unwrap(), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let comparison = cx.update(|cx| view.read(cx).comparison()).unwrap();
    assert_eq!(
        comparison.yours, 0,
        "a key typed in the filter chose nothing"
    );
    assert_eq!(
        cx.update(|cx| view.read(cx).filter.read(cx).text().to_string()),
        "2"
    );
}

#[test]
fn a_comparison_holds_the_watcher_and_ends_when_the_mods_are_read_again() {
    let (_tmp, mut cx, mods) = opened_with(shared_textures);
    cx.update(|cx| mods.update(cx, |mods, cx| mods.compare_first(cx)));
    assert!(cx.update(|cx| mods.read(cx).held(cx)));
    let app = cx.update(|cx| crate::ui::app(cx));
    crate::jobs::waiting_here(|| app.rescan());
    cx.run_until_parked();
    assert!(cx.update(|cx| mods.read(cx).comparing.is_none()));
    assert!(!cx.update(|cx| mods.read(cx).held(cx)));
}

pub(super) fn textures_of_the_game(root: &std::path::Path) {
    use crate::workspace::textures::game::{pack, packed_square};
    shared_textures(root);
    let (wall, other) = (packed_square(4, [9, 9, 9, 255]), packed_square(8, [1; 4]));
    pack(
        &root.join("fx/game/Assets.zip"),
        &[
            ("Resources/Textures/Things/Wall.psd.dds", &wall),
            ("Resources/Textures/Things/Shared.png.dds", &other),
            ("Resources/Textures/Things/Only.png.dds", &other),
        ],
    );
}

pub(super) fn choose_first_replacing(mods: &mut Mods, cx: &mut gpui::Context<Mods>) -> bool {
    let app = crate::ui::app(cx);
    let ids: Vec<_> = mods.active.rows.iter().filter_map(|r| r.mod_id).collect();
    let replaces = |id: &ModId| app.game_textures_replaced(*id) > 0;
    let found = crate::jobs::waiting_here(|| ids.into_iter().find(replaces));
    if let Some(id) = found {
        mods.choose(Side::Active, id, cx);
    }
    found.is_some()
}

pub(super) fn compare_first_with_game(mods: &mut Mods, cx: &mut gpui::Context<Mods>) {
    if choose_first_replacing(mods, cx) {
        mods.compare_with_game(cx);
    }
}

#[test]
fn a_mod_is_compared_with_the_game_s_own_textures() {
    let (_tmp, mut cx, mods) = opened_with(textures_of_the_game);
    cx.update(|cx| mods.update(cx, compare_first_with_game));
    let view = cx.update(|cx| mods.read(cx).comparing.clone()).unwrap();
    let comparison = cx.update(|cx| view.read(cx).comparison()).unwrap();
    assert_eq!((comparison.total, comparison.kept_earlier), (2, 0));
    assert_eq!(comparison.earlier.name, "RimWorld");
    let shown =
        |t: &crate::workspace::textures::Shared| std::path::Path::new(&t.earlier_shown).is_file();
    for _ in 0..300 {
        if comparison.textures.iter().any(shown) {
            break;
        }
        crate::ui::made_up::step(&cx);
    }
    assert_eq!(
        comparison.textures.iter().filter(|t| shown(t)).count(),
        1,
        "only the texture looked at is taken out of the game's pack"
    );
    cx.update(|cx| mods.update(cx, |mods, cx| mods.keep_all_compared(true, cx)));
    cx.run_until_parked();
    let comparison = cx.update(|cx| view.read(cx).comparison()).unwrap();
    assert_eq!(comparison.kept_earlier, 2, "the game's own are used again");
}

#[test]
fn a_texture_compared_is_opened_from_its_menu_and_its_folder_where_it_has_one() {
    let menu_of = |setup: fn(&std::path::Path), open: fn(&mut Mods, &mut Context<Mods>), one| {
        let (_tmp, mut cx, mods) = opened_with(setup);
        cx.update(|cx| mods.update(cx, open));
        let view = cx.update(|cx| mods.read(cx).comparing.clone()).unwrap();
        let window = cx.update(|cx| cx.windows()[0]);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| {
                let texture = view.comparison().unwrap().textures[0].clone();
                view.open_menu(&texture, one, gpui::Point::default(), window, cx);
            });
            crate::ui::menu::texts(cx)
        })
        .unwrap()
    };
    let (image, folder) = ("Open image", "Open folder");
    let with_game = menu_of(textures_of_the_game, compare_first_with_game, None);
    assert_eq!(with_game[..3], ["RimWorld", image, "-"], "it has no folder");
    assert_eq!(with_game[4..], [image, folder]);
    let of_mods = menu_of(
        shared_textures,
        |mods, cx| mods.compare_first(cx),
        Some(true),
    );
    assert_eq!(of_mods, [image, folder]);
}

#[test]
fn stepping_to_a_texture_of_the_game_not_unpacked_yet_stays_in_difference() {
    let (_tmp, mut cx, mods) = opened_with(|root| {
        textures_of_the_game(root);
        let square = crate::workspace::textures::game::packed_square(4, [9, 9, 9, 255]);
        crate::workspace::textures::game::pack(
            &root.join("fx/game/Assets.zip"),
            &[
                ("Resources/Textures/Things/Wall.psd.dds", &square),
                ("Resources/Textures/Things/Shared.png.dds", &square),
            ],
        );
    });
    cx.update(|cx| mods.update(cx, compare_first_with_game));
    let view = cx.update(|cx| mods.read(cx).comparing.clone()).unwrap();
    let settled = |cx: &mut HeadlessAppContext, at: usize| {
        for _ in 0..300 {
            let window = cx.update(|cx| cx.windows()[0]);
            cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let found = cx.update(|cx| view.read(cx).difference_of().map(|(of, _)| of));
            if found == Some(at) {
                return;
            }
            crate::ui::made_up::step(cx);
        }
        let mode = cx.update(|cx| view.read(cx).mode);
        panic!("no difference of texture {at}, in mode {mode}");
    };
    for _ in 0..20 {
        crate::ui::made_up::step(&cx);
    }
    cx.update(|cx| view.update(cx, |view, cx| view.look_at(0, 2, cx)));
    settled(&mut cx, 0);
    cx.update(|cx| view.update(cx, |view, cx| view.look_at(1, 2, cx)));
    settled(&mut cx, 1);
    assert_eq!(cx.update(|cx| view.read(cx).mode), 2);
}

#[test]
fn every_texture_of_the_game_the_active_mods_replace_is_in_one_list() {
    let (tmp, mut cx, mods) = opened_with(textures_of_the_game);
    cx.update(|cx| crate::ui::navigate::go(crate::ui::navigate::Go::CompareWithGame, cx));
    cx.run_until_parked();
    let view = cx.update(|cx| mods.read(cx).comparing.clone()).unwrap();
    let compared = |cx: &mut HeadlessAppContext| {
        for _ in 0..300 {
            if let Some(found) = cx.update(|cx| view.read(cx).comparison()) {
                return found;
            }
            crate::ui::made_up::step(cx);
        }
        panic!("the mods were not compared with the game");
    };
    let all = compared(&mut cx);
    assert_eq!((all.total, all.kept_earlier), (2, 0));
    let last = "Fixture Mod 035";
    assert_eq!(all.mods, [(last.to_string(), 2)], "the last loaded is used");
    assert_eq!(all.textures[0].others.len(), 1);
    assert_eq!(all.filtered("mod 035").len(), 2);
    assert_eq!(all.filtered("mod 038").len(), 0);

    let file = |n: &str| {
        let of = format!("fx/game/Mods/fixture-{n}/Textures/Things/Shared.png");
        tmp.path().join(of).is_file()
    };
    let app = cx.update(|cx| crate::ui::app(cx));
    crate::jobs::waiting_here(|| app.keep_textures(&[&all.textures[0]], true)).unwrap();
    assert!(!file("035") && !file("038"), "no mod's version is left");
    let again = crate::jobs::waiting_here(|| app.compare_every_mod_with_game()).unwrap();
    assert_eq!((again.total, again.kept_earlier), (2, 1));
    crate::jobs::waiting_here(|| app.keep_textures(&[&again.textures[0]], false)).unwrap();
    assert!(file("035") && !file("038"), "the one shown is used again");

    cx.run_until_parked();
    cx.update(|cx| mods.update(cx, |mods, cx| mods.compared_named(last, cx)));
    let filter = cx.update(|cx| view.read(cx).filter.read(cx).text().to_string());
    assert_eq!(filter, last);
}

#[test]
fn the_folders_of_a_comparison_close_and_the_keys_pass_over_them() {
    let (_tmp, mut cx, mods) = opened_with(|root| {
        textures_of_the_game(root);
        let inside = root.join("fx/game/Mods/fixture-038/Textures/Things/Building");
        std::fs::create_dir_all(&inside).unwrap();
        image::RgbaImage::new(4, 4)
            .save(inside.join("Door.png"))
            .unwrap();
        let square = crate::workspace::textures::game::packed_square(4, [9, 9, 9, 255]);
        crate::workspace::textures::game::pack(
            &root.join("fx/game/Assets.zip"),
            &[
                ("Resources/Textures/Things/Wall.psd.dds", &square),
                ("Resources/Textures/Things/Shared.png.dds", &square),
                ("Resources/Textures/Things/Building/Door.png.dds", &square),
            ],
        );
    });
    cx.update(|cx| mods.update(cx, |mods, cx| mods.compare_every_mod(cx)));
    let view = cx.update(|cx| mods.read(cx).comparing.clone()).unwrap();
    for _ in 0..300 {
        if cx.update(|cx| view.read(cx).comparison().is_some()) {
            break;
        }
        crate::ui::made_up::step(&cx);
    }
    let told = |cx: &mut HeadlessAppContext,
                act: fn(&mut CompareView, &mut Context<CompareView>)| {
        cx.update(|cx| view.update(cx, act));
        cx.run_until_parked();
        cx.update(|cx| (view.read(cx).names(), view.read(cx).chosen_name()))
    };
    let (shared, wall, door) = ("things/shared", "things/wall", "things/building/door");
    let (all, chosen) = told(&mut cx, |_, _| {});
    assert_eq!(all, ["things/", shared, wall, "things/building/", door]);
    assert_eq!(chosen, shared);

    told(&mut cx, |view, cx| view.step(1, cx));
    let (_, chosen) = told(&mut cx, |view, cx| view.step(1, cx));
    assert_eq!(chosen, door, "the folder's own row is passed over");
    let (listed, chosen) = told(&mut cx, |view, cx| view.fold("things/building", cx));
    assert_eq!(listed, ["things/", shared, wall, "things/building/"]);
    assert_eq!(chosen, door, "closing its folder leaves the texture shown");
    let (_, chosen) = told(&mut cx, |view, cx| view.step(-1, cx));
    assert_eq!(chosen, wall);
    let (_, chosen) = told(&mut cx, |view, cx| view.step(1, cx));
    assert_eq!(chosen, wall, "what a closed folder holds is passed over");

    let typed = |text: &'static str| {
        move |view: &mut CompareView, cx: &mut Context<CompareView>| {
            view.filter
                .update(cx, |filter, cx| filter.set_text(text, cx))
        }
    };
    cx.update(|cx| view.update(cx, typed("door")));
    let (listed, chosen) = told(&mut cx, |_, _| {});
    assert_eq!(listed, ["things/", "things/building/", door]);
    assert_eq!(
        chosen, door,
        "what is looked for is never in a closed folder"
    );
    cx.update(|cx| view.update(cx, typed("")));
    let (listed, _) = told(&mut cx, |_, _| {});
    assert_eq!(listed.len(), 4, "closed as it was before");

    let (listed, _) = told(&mut cx, |view, cx| view.fold_all(cx));
    assert_eq!(listed.len(), 5, "one press opens all where any is closed");
    let (listed, _) = told(&mut cx, |view, cx| view.fold_all(cx));
    assert_eq!(listed, ["things/"]);
    let (listed, _) = told(&mut cx, |view, cx| view.fold_all(cx));
    assert_eq!(listed.len(), 5);
}

#[test]
fn a_faint_texture_can_be_raised_once_unpacked_and_after_the_textures_are_read_again() {
    let (_tmp, mut cx, mods) = opened_with(textures_of_the_game);
    cx.update(|cx| mods.update(cx, compare_first_with_game));
    let view = cx.update(|cx| mods.read(cx).comparing.clone()).unwrap();
    let raised = |cx: &mut HeadlessAppContext| {
        for _ in 0..300 {
            let window = cx.update(|cx| cx.windows()[0]);
            cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            if let Some(file) = cx.update(|cx| view.read(cx).raised_earlier()) {
                return file;
            }
            crate::ui::made_up::step(cx);
        }
        panic!("the game's faint texture was never raised");
    };
    for _ in 0..20 {
        crate::ui::made_up::step(&cx);
    }
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.look_at(0, 0, cx);
            assert_eq!(view.chosen_name(), "things/shared");
            view.boost(cx);
        })
    });
    let file = raised(&mut cx);
    let pixel = image::open(&file).unwrap().to_rgba8().get_pixel(0, 0).0;
    assert_eq!(pixel, [1, 1, 1, 255]);
    cx.update(|cx| view.update(cx, |view, cx| view.reload(cx)));
    assert_eq!(raised(&mut cx), file);
}
