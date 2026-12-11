//! The one compositor: a picture, the project's view and fit, and the overlays, drawn the same
//! way for the preview (from a shrunk picture) and for the export (from the full one), so the
//! preview is what gets exported.

use std::sync::OnceLock;

use ab_glyph::{Font, FontRef, ScaleFont};
use image::imageops::{self, FilterType};
use image::{Rgb, RgbImage};

use super::frames::{GameDate, quadrum_name};
use super::project::{Corner, DateForm, Fit, Overlay, Style, View};
use crate::tr;

/// Where a letterboxed (Contain) picture's bars are: the dark of RimHub's own windows.
const BARS: Rgb<u8> = Rgb([18, 18, 22]);

static FONT: OnceLock<Option<FontRef<'static>>> = OnceLock::new();

fn font() -> Option<&'static FontRef<'static>> {
    FONT.get_or_init(|| {
        FontRef::try_from_slice(include_bytes!("../../assets/Inter-SemiBold.ttf")).ok()
    })
    .as_ref()
}

/// What the overlays say about one picture.
#[derive(Clone, Debug, PartialEq)]
pub struct About {
    pub date: Option<GameDate>,
    /// The colony's first picture, for "Year 4" and "Day 187".
    pub first: Option<GameDate>,
    /// The settlement or colony name to write when the overlay asks for it.
    pub name: String,
    /// 1 or more: the year's size while it pops.
    pub pop: f32,
}

/// The text of the date overlay.
pub fn date_text(date: GameDate, first: Option<GameDate>, form: DateForm, hour: bool) -> String {
    let mut text = match form {
        DateForm::Full => tr!(
            "{} · {} {}",
            date.year,
            quadrum_name(date.quadrum),
            date.day
        ),
        DateForm::Year => {
            let n = date
                .year
                .saturating_sub(first.map_or(date.year, |f| f.year))
                + 1;
            tr!("Year {}, {}", n, quadrum_name(date.quadrum))
        }
        DateForm::Day => {
            let days = |d: GameDate| d.year * 60 + u32::from(d.quadrum - 1) * 15 + u32::from(d.day);
            let n = match first {
                Some(f) => days(date).saturating_sub(days(f)) + 1,
                None => days(date) % 60,
            };
            tr!("Day {}", n)
        }
    };
    if hour {
        text.push_str(&format!(", {:02}h", date.hour));
    }
    text
}

/// What the picture looks like at `year_pop` frames after a year turned: 1.6 times as big,
/// settling to 1 over `fps` frames (about a second).
pub fn pop(frames_since_year: usize, fps: u32) -> f32 {
    let t = frames_since_year as f32 / fps.max(1) as f32;
    1.0 + 0.6 * (1.0 - t).max(0.0)
}

/// The region of a `src`-pixel picture the view shows, as `(x, y, w, h)`: for Cover, the part of
/// the shape of `out`; for Contain, the whole shape of the picture, each `1/zoom` as large
/// around the view's centre and kept inside the picture.
pub fn region(src: (u32, u32), out: (u32, u32), fit: Fit, view: View) -> (u32, u32, u32, u32) {
    let view = view.clamped();
    let (sw, sh) = (src.0.max(1) as f32, src.1.max(1) as f32);
    let (mut w, mut h) = match fit {
        Fit::Contain => (sw, sh),
        Fit::Cover => {
            let aspect = out.0.max(1) as f32 / out.1.max(1) as f32;
            if sw / sh > aspect {
                (sh * aspect, sh)
            } else {
                (sw, sw / aspect)
            }
        }
    };
    w = (w / view.zoom).max(1.0);
    h = (h / view.zoom).max(1.0);
    let x = (view.x * sw - w / 2.0).clamp(0.0, (sw - w).max(0.0));
    let y = (view.y * sh - h / 2.0).clamp(0.0, (sh - h).max(0.0));
    (
        x.round() as u32,
        y.round() as u32,
        (w.round() as u32).clamp(1, src.0.max(1)),
        (h.round() as u32).clamp(1, src.1.max(1)),
    )
}

/// The picture for `out` pixels: the view's region fitted (Contain pads with the dark bars,
/// Cover fills), then the overlays.
pub fn compose(
    src: &RgbImage,
    fit: Fit,
    view: View,
    overlay: &Overlay,
    about: &About,
    out: (u32, u32),
) -> RgbImage {
    let (out_w, out_h) = (out.0.max(2), out.1.max(2));
    let (x, y, w, h) = region(src.dimensions(), (out_w, out_h), fit, view);
    let part = imageops::crop_imm(src, x, y, w, h);
    let mut canvas = match fit {
        Fit::Cover => imageops::resize(&*part, out_w, out_h, FilterType::Triangle),
        Fit::Contain => {
            let scale = (out_w as f32 / w as f32).min(out_h as f32 / h as f32);
            let (fw, fh) = (
                ((w as f32 * scale).round() as u32).clamp(1, out_w),
                ((h as f32 * scale).round() as u32).clamp(1, out_h),
            );
            let fitted = imageops::resize(&*part, fw, fh, FilterType::Triangle);
            let mut bars = RgbImage::from_pixel(out_w, out_h, BARS);
            imageops::replace(
                &mut bars,
                &fitted,
                i64::from((out_w - fw) / 2),
                i64::from((out_h - fh) / 2),
            );
            bars
        }
    };
    draw_overlays(&mut canvas, overlay, about);
    canvas
}

/// The date and name, in the corners the overlay names.
pub fn draw_overlays(img: &mut RgbImage, overlay: &Overlay, about: &About) {
    let px = img.height() as f32 * 0.05 * overlay.scale.clamp(0.5, 2.0);
    if overlay.name {
        let text = overlay
            .name_text
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(&about.name);
        if !text.is_empty() {
            draw_text(img, text, px, overlay.name_corner, overlay.style);
        }
    }
    if overlay.date
        && let Some(date) = about.date
    {
        let text = date_text(date, about.first, overlay.date_form, overlay.hour);
        let grow = if overlay.year_pop { about.pop } else { 1.0 };
        draw_text(img, &text, px * grow, overlay.date_corner, overlay.style);
    }
}

struct Colours {
    text: [f32; 3],
    band: Option<([f32; 3], f32)>,
    edge: Option<[f32; 3]>,
    shadow: bool,
}

fn colours(style: Style) -> Colours {
    match style {
        Style::Plain => Colours {
            text: [255.0, 255.0, 255.0],
            band: None,
            edge: None,
            shadow: true,
        },
        Style::Plaque => Colours {
            text: [245.0, 245.0, 245.0],
            band: Some(([20.0, 20.0, 24.0], 0.78)),
            edge: None,
            shadow: false,
        },
        // The game's parchment tones: warm paper, brown ink and edge.
        Style::RimWorld => Colours {
            text: [58.0, 42.0, 26.0],
            band: Some(([226.0, 212.0, 176.0], 0.93)),
            edge: Some([112.0, 88.0, 52.0]),
            shadow: false,
        },
    }
}

fn blend(img: &mut RgbImage, x: i64, y: i64, colour: [f32; 3], alpha: f32) {
    if x < 0 || y < 0 || x >= i64::from(img.width()) || y >= i64::from(img.height()) {
        return;
    }
    let p = img.get_pixel_mut(x as u32, y as u32);
    for c in 0..3 {
        p.0[c] = (f32::from(p.0[c]) * (1.0 - alpha) + colour[c] * alpha).round() as u8;
    }
}

/// The text's width and its line height at `px`.
fn measure(font: &impl Font, text: &str, px: f32) -> (f32, f32) {
    let scaled = font.as_scaled(px);
    let mut width = 0.0;
    let mut last = None;
    for ch in text.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(prev) = last {
            width += scaled.kern(prev, id);
        }
        width += scaled.h_advance(id);
        last = Some(id);
    }
    (width, scaled.ascent() - scaled.descent())
}

/// Writes `text` at `px` pixels high in `corner`, in the look of `style`.
pub fn draw_text(img: &mut RgbImage, text: &str, px: f32, corner: Corner, style: Style) {
    let Some(font) = font() else { return };
    let px = px.max(6.0);
    let scaled = font.as_scaled(px);
    let (width, height) = measure(font, text, px);
    let look = colours(style);
    let pad = if look.band.is_some() { px * 0.4 } else { 0.0 };
    let margin = px * 0.7;
    let (box_w, box_h) = (width + 2.0 * pad, height + 2.0 * pad);
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    let left = match corner {
        Corner::TopLeft | Corner::BottomLeft => margin,
        Corner::TopRight | Corner::BottomRight => iw - margin - box_w,
    };
    let top = match corner {
        Corner::TopLeft | Corner::TopRight => margin,
        Corner::BottomLeft | Corner::BottomRight => ih - margin - box_h,
    };
    if let Some((fill, alpha)) = look.band {
        let radius = px * 0.35;
        let edge = (px / 14.0).max(1.0);
        for y in top.floor() as i64..(top + box_h).ceil() as i64 {
            for x in left.floor() as i64..(left + box_w).ceil() as i64 {
                let (fx, fy) = (x as f32 + 0.5 - left, y as f32 + 0.5 - top);
                // Distance inside the rounded rectangle's edge; negative means outside.
                let (dx, dy) = (fx.min(box_w - fx), fy.min(box_h - fy));
                let inside = if dx < radius && dy < radius {
                    radius - ((radius - dx).powi(2) + (radius - dy).powi(2)).sqrt()
                } else {
                    dx.min(dy)
                };
                if inside < 0.0 {
                    continue;
                }
                match look.edge {
                    Some(colour) if inside < edge => blend(img, x, y, colour, 0.95),
                    _ => blend(img, x, y, fill, alpha),
                }
            }
        }
    }
    let draw = |img: &mut RgbImage, dx: f32, dy: f32, colour: [f32; 3], strength: f32| {
        let mut x = left + pad + dx;
        let baseline = top + pad + scaled.ascent() + dy;
        let mut last = None;
        for ch in text.chars() {
            let id = scaled.glyph_id(ch);
            if let Some(prev) = last {
                x += scaled.kern(prev, id);
            }
            let glyph = id.with_scale_and_position(px, ab_glyph::point(x, baseline));
            if let Some(outline) = font.outline_glyph(glyph) {
                let at = outline.px_bounds();
                outline.draw(|gx, gy, cover| {
                    blend(
                        img,
                        at.min.x as i64 + i64::from(gx),
                        at.min.y as i64 + i64::from(gy),
                        colour,
                        cover * strength,
                    );
                });
            }
            x += scaled.h_advance(id);
            last = Some(id);
        }
    };
    if look.shadow {
        let d = (px / 14.0).max(1.0);
        draw(img, d, d, [0.0, 0.0, 0.0], 0.6);
    }
    draw(img, 0.0, 0.0, look.text, 1.0);
}

/// Shrinks a picture to fit `longest` pixels on its longer side, for the preview cache. Uses
/// the cheap downscale: a full-size picture is far larger than anything shown.
pub fn shrink(img: &image::DynamicImage, longest: u32) -> RgbImage {
    let (w, h) = (img.width(), img.height());
    if w.max(h) <= longest {
        return img.to_rgb8();
    }
    img.thumbnail(longest, longest).to_rgb8()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: u32, quadrum: u8, day: u8) -> GameDate {
        GameDate {
            year,
            quadrum,
            day,
            hour: 8,
        }
    }

    fn about(d: Option<GameDate>) -> About {
        About {
            date: d,
            first: Some(date(5500, 1, 1)),
            name: "Greenhaven".into(),
            pop: 1.0,
        }
    }

    /// Left half red, right half blue, so crops and fits show in the pixels.
    fn halves(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, _| {
            if x < w / 2 {
                Rgb([220, 20, 20])
            } else {
                Rgb([20, 20, 220])
            }
        })
    }

    fn plain() -> Overlay {
        Overlay {
            date: false,
            ..Overlay::default()
        }
    }

    #[test]
    fn overlay_text_forms() {
        let d = date(5503, 2, 7);
        assert_eq!(date_text(d, None, DateForm::Full, false), "5503 · Jugust 7");
        assert_eq!(
            date_text(d, None, DateForm::Full, true),
            "5503 · Jugust 7, 08h"
        );
        assert_eq!(
            date_text(d, Some(date(5500, 1, 1)), DateForm::Year, false),
            "Year 4, Jugust"
        );
        // Three years, a quadrum and six days after the first day: day 3*60 + 15 + 6 + 1.
        assert_eq!(
            date_text(d, Some(date(5500, 1, 1)), DateForm::Day, false),
            "Day 202"
        );
    }

    #[test]
    fn the_output_is_the_asked_size_and_cover_fills_it() {
        let out = compose(
            &halves(100, 100),
            Fit::Cover,
            View::default(),
            &plain(),
            &about(None),
            (160, 90),
        );
        assert_eq!(out.dimensions(), (160, 90));
        // Every pixel is picture: no bars anywhere.
        assert!(out.pixels().all(|p| *p != BARS));
        assert_eq!(out.get_pixel(5, 45).0[0], 220);
        assert_eq!(out.get_pixel(155, 45).0[2], 220);
    }

    #[test]
    fn contain_pads_with_the_dark_bars() {
        let out = compose(
            &halves(100, 100),
            Fit::Contain,
            View::default(),
            &plain(),
            &about(None),
            (160, 90),
        );
        assert_eq!(out.dimensions(), (160, 90));
        assert_eq!(*out.get_pixel(2, 45), BARS);
        assert_eq!(*out.get_pixel(157, 45), BARS);
        assert_eq!(out.get_pixel(60, 45).0[0], 220);
        assert_eq!(out.get_pixel(100, 45).0[2], 220);
    }

    #[test]
    fn crop_keeps_the_aspect_and_stays_inside_the_picture() {
        let out = (160, 90);
        let (_, _, w, h) = region((100, 100), out, Fit::Cover, View::default());
        assert_eq!((w, h), (100, 56));
        let zoomed = View {
            zoom: 2.0,
            x: 0.0,
            y: 1.0,
        };
        let (x, y, w, h) = region((100, 100), out, Fit::Cover, zoomed);
        assert_eq!((x, w, h), (0, 50, 28));
        assert_eq!(y + h, 100, "pushed against the bottom edge, not past it");
        let ratio = w as f32 / h as f32;
        assert!((ratio - 160.0 / 90.0).abs() < 0.06);
        // Zoomed onto the right edge of the picture, the output shows blue only.
        let right = View {
            zoom: 4.0,
            x: 1.0,
            y: 0.5,
        };
        let img = compose(
            &halves(100, 100),
            Fit::Cover,
            right,
            &plain(),
            &about(None),
            (160, 90),
        );
        assert!(img.pixels().all(|p| p.0[2] == 220));
    }

    #[test]
    fn the_overlay_draws_only_in_its_corner() {
        let src = RgbImage::from_pixel(100, 100, Rgb([60, 120, 60]));
        let plain_out = compose(
            &src,
            Fit::Cover,
            View::default(),
            &plain(),
            &about(Some(date(5503, 2, 7))),
            (320, 180),
        );
        let with = Overlay {
            style: Style::Plaque,
            ..Overlay::default()
        };
        let out = compose(
            &src,
            Fit::Cover,
            View::default(),
            &with,
            &about(Some(date(5503, 2, 7))),
            (320, 180),
        );
        let mut changed = (u32::MAX, u32::MAX, 0, 0);
        for (x, y, p) in out.enumerate_pixels() {
            if p != plain_out.get_pixel(x, y) {
                changed = (
                    changed.0.min(x),
                    changed.1.min(y),
                    changed.2.max(x),
                    changed.3.max(y),
                );
            }
        }
        assert!(changed.2 > 0, "something was drawn");
        assert!(
            changed.0 > 160 && changed.1 > 90,
            "bottom right: {changed:?}"
        );
        // The top left is untouched.
        assert_eq!(out.get_pixel(5, 5), plain_out.get_pixel(5, 5));
    }

    #[test]
    fn each_look_draws_and_a_name_goes_to_its_own_corner() {
        let src = RgbImage::from_pixel(50, 50, Rgb([60, 120, 60]));
        for style in Style::ALL {
            let overlay = Overlay {
                style,
                name: true,
                ..Overlay::default()
            };
            let out = compose(
                &src,
                Fit::Cover,
                View::default(),
                &overlay,
                &about(Some(date(5503, 2, 7))),
                (320, 180),
            );
            let base = RgbImage::from_pixel(320, 180, Rgb([60, 120, 60]));
            let differs = |x0: u32, y0: u32, x1: u32, y1: u32| {
                (y0..y1).any(|y| (x0..x1).any(|x| out.get_pixel(x, y) != base.get_pixel(x, y)))
            };
            assert!(differs(0, 0, 160, 90), "{style:?}: name at the top left");
            assert!(
                differs(160, 90, 320, 180),
                "{style:?}: date at the bottom right"
            );
            assert!(!differs(160, 0, 320, 90), "{style:?}: top right is clean");
        }
    }

    #[test]
    fn the_year_pops_and_settles() {
        assert!(pop(0, 24) > 1.5);
        assert_eq!(pop(24, 24), 1.0);
        assert!(pop(12, 24) < pop(0, 24));
    }
}
