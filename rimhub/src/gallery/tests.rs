use super::*;
use crate::workshop::{Shown, Workshop};

fn workshop_open(s: &mut App) {
    s.apply(&Action::Screen {
        screen: Screen::Workshop,
    })
    .unwrap();
    s.apply(&Action::WorkshopSelect {
        id: Some("3100000002".into()),
    })
    .unwrap();
}

fn states(s: &App) -> Vec<&'static str> {
    s.gallery
        .open
        .as_ref()
        .map(|o| o.items.iter().map(|i| i.got.said()).collect())
        .unwrap_or_default()
}

#[test]
fn a_made_up_items_pictures_open_step_round_and_close() {
    let mut s = App::demo();
    workshop_open(&mut s);
    s.apply(&Action::GalleryOpen {
        source: Source::Workshop,
        index: 0,
        name: None,
    })
    .unwrap();
    let o = s.gallery.open.as_ref().unwrap();
    assert_eq!(o.source, Source::Workshop);
    assert!(
        o.items.len() >= 2,
        "the preview and the description's picture"
    );
    assert_eq!(o.items[0].label, "Preview");
    assert!(o.items[1].label.starts_with("From the description"));
    assert!(s.notice.contains("(1 of"), "{}", s.notice);
    // Only the one showing is ready: nothing is fetched (or painted) ahead.
    assert_eq!(states(&s)[0], "ready");
    assert_eq!(states(&s)[1], "waiting");

    s.apply(&Action::GalleryStep { by: 1 }).unwrap();
    assert_eq!(s.gallery.open.as_ref().unwrap().at, 1);
    assert_eq!(states(&s)[1], "ready", "made up: painted in memory");
    let n = s.gallery.open.as_ref().unwrap().items.len();
    s.apply(&Action::GalleryStep { by: -2 }).unwrap();
    assert_eq!(
        s.gallery.open.as_ref().unwrap().at,
        n - 1,
        "round the start"
    );
    s.apply(&Action::GalleryGo { index: 0 }).unwrap();
    assert_eq!(s.gallery.open.as_ref().unwrap().at, 0);
    assert!(s.apply(&Action::GalleryGo { index: n }).is_err());

    s.apply(&Action::GalleryClose).unwrap();
    assert!(!s.gallery.is_open());
    assert!(s.apply(&Action::GalleryClose).is_err());
    assert!(s.apply(&Action::GalleryStep { by: 1 }).is_err());
}

#[test]
fn the_details_columns_pictures_are_ready_at_once() {
    let mut s = App::demo();
    workshop_open(&mut s);
    assert!(s.workshop.hero.is_some(), "the details column painted it");
    s.apply(&Action::GalleryOpen {
        source: Source::Workshop,
        index: 0,
        name: None,
    })
    .unwrap();
    let o = s.gallery.open.as_ref().unwrap();
    match (&o.items[0].got, &s.workshop.hero) {
        (Got::Ready(Picture::Painted(a)), Some(Picture::Painted(b))) => {
            assert_eq!(a.with_rgba(|w, h, _| (w, h)), b.with_rgba(|w, h, _| (w, h)));
        }
        _ => panic!("the hero is shown as it is"),
    }
}

#[test]
fn the_workshops_pictures_need_an_opened_item_and_a_sensible_index() {
    let mut s = App::demo();
    s.apply(&Action::Screen {
        screen: Screen::Workshop,
    })
    .unwrap();
    let open = |index| Action::GalleryOpen {
        source: Source::Workshop,
        index,
        name: None,
    };
    assert!(s.apply(&open(0)).is_err(), "nothing opened yet");
    s.apply(&Action::WorkshopSelect {
        id: Some("3100000002".into()),
    })
    .unwrap();
    assert!(s.apply(&open(99)).is_err());
    assert!(!s.gallery.is_open());
    s.apply(&open(1)).unwrap();
    assert_eq!(s.gallery.open.as_ref().unwrap().at, 1);
}

#[test]
fn a_made_up_mods_pictures_and_its_workshop_pictures_on_asking() {
    let mut s = App::demo();
    let uid = 5;
    s.apply(&Action::GalleryOpen {
        source: Source::Mod,
        index: 1,
        name: Some(format!("#{uid}")),
    })
    .unwrap();
    let o = s.gallery.open.as_ref().unwrap();
    assert_eq!(o.uid, Some(uid));
    assert_eq!(o.items.len(), 2);
    assert_eq!(o.at, 1);
    assert_eq!(o.extra, Extra::Offered);
    assert_eq!(states(&s), ["waiting", "ready"]);

    s.apply(&Action::GalleryWorkshop).unwrap();
    let o = s.gallery.open.as_ref().unwrap();
    assert_eq!(o.extra, Extra::Added(3));
    assert_eq!(o.items.len(), 5);
    assert_eq!(o.at, 2, "shows the first one added");
    assert_eq!(o.items[2].label, "Workshop screenshot 1");
    assert!(s.apply(&Action::GalleryWorkshop).is_err(), "added already");
}

#[test]
fn a_workshop_items_pictures_offer_no_more_from_the_workshop() {
    let mut s = App::demo();
    workshop_open(&mut s);
    s.apply(&Action::GalleryOpen {
        source: Source::Workshop,
        index: 0,
        name: None,
    })
    .unwrap();
    assert_eq!(s.gallery.open.as_ref().unwrap().extra, Extra::None);
    assert!(s.apply(&Action::GalleryWorkshop).is_err());
    assert!(
        s.apply(&Action::GalleryOpen {
            source: Source::Workshop,
            index: 0,
            name: Some("Harmony".into()),
        })
        .is_err(),
        "the Workshop's pictures are the opened item's"
    );
}

/// An item as a window would hold it, but with nowhere to keep pictures or pictures no one may
/// fetch: the viewer says so, and the network is never reached.
fn real_item(s: &mut App, own: Option<PathBuf>, preview: &str) {
    s.workshop = Workshop::new(Mode::Window {
        own,
        rimstack: None,
    });
    s.workshop.selected = Some("1".into());
    s.workshop.shown = Some(Shown {
        id: "1".into(),
        title: "Somebody's mod".into(),
        preview_url: preview.into(),
        ..Shown::default()
    });
    s.screen = Screen::Workshop;
}

#[test]
fn without_a_folder_to_keep_it_a_picture_fails_and_says_why() {
    let mut s = App::demo();
    real_item(&mut s, None, "https://images.steamusercontent.com/ugc/1/A/");
    s.apply(&Action::GalleryOpen {
        source: Source::Workshop,
        index: 0,
        name: None,
    })
    .unwrap();
    match &s.gallery.current().unwrap().got {
        Got::Failed(why) => assert!(why.contains("no folder"), "{why}"),
        _ => panic!("failed"),
    }
}

#[test]
fn a_picture_from_elsewhere_than_steam_is_refused_and_can_be_tried_again() {
    let dir = std::env::temp_dir().join(format!("rimhub-gallery-refused-{}", std::process::id()));
    let mut s = App::demo();
    real_item(
        &mut s,
        Some(dir.clone()),
        "https://pictures.example.com/a.png",
    );
    s.apply(&Action::GalleryOpen {
        source: Source::Workshop,
        index: 0,
        name: None,
    })
    .unwrap();
    assert_eq!(states(&s), ["failed"]);
    let described = describe(&s);
    assert!(described["items"][0]["problem"].as_str().is_some());
    // Going to it again asks again (and is refused again, without the network).
    s.apply(&Action::GalleryGo { index: 0 }).unwrap();
    assert_eq!(states(&s), ["failed"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_mods_about_folder_offers_its_other_pictures_by_name() {
    let dir = std::env::temp_dir().join(format!("rimhub-gallery-about-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in [
        "Preview.png",
        "ModIcon.png",
        "b.JPG",
        "About.xml",
        "x.png.rimstack-hidden",
    ] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    let preview = dir.join("Preview.png");
    let found: Vec<String> = list_about(&dir, Some(&preview))
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(found, ["ModIcon.png", "b.JPG"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_descriptions_pictures_are_steams_or_any_https_hosts() {
    let items = text_items(
        "[img]https://images.steamusercontent.com/ugc/9/B/[/img] words \
         [img]https://i.imgur.com/a.png[/img] [img]http://plain.example.com/b.png[/img]",
    );
    let places: Vec<&Place> = items.iter().map(|i| &i.place).collect();
    assert!(matches!(places[0], Place::Steam(_)));
    assert!(matches!(places[1], Place::Text(_)));
    assert_eq!(items.len(), 2, "plain http is left out");
}

#[test]
fn a_made_up_picture_is_the_same_each_time_and_differs_by_seed() {
    let a = painted("one").with_rgba(|_, _, px| px.to_vec()).unwrap();
    let b = painted("one").with_rgba(|_, _, px| px.to_vec()).unwrap();
    let c = painted("two").with_rgba(|_, _, px| px.to_vec()).unwrap();
    assert_eq!(a, b);
    assert_ne!(a, c);
}
