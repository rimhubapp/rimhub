//! Guided setup: what Progress Renderer's settings file should say so the player gets one small
//! picture a day without learning its settings page, and what that costs in disk. Pure: callers
//! read and write the bytes (`mod_settings::write::import` does the writing).
//!
//! The game's `Scribe` leaves out every key that is at its default, so a real file lacks most of
//! the keys: setup *inserts* the missing ones (`xml::Doc::insert_child`) and edits the present
//! ones in place, keeping the file's byte-order mark, line endings and indent.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::language::tr;
use crate::mod_settings::xml::Doc;
use crate::tr;

/// Progress Renderer's settings class: a file that names another is a newer one RimHub doesn't
/// know, and is left alone.
pub const CLASS: &str = "ProgressRenderer.PrModSettings";
/// Where the settings block is in a file written by the game.
const BLOCK: &str = "SettingsBlock/ModSettings";
/// `whichInterval` indexes this: hours between pictures.
pub const INTERVALS: [u32; 15] = [360, 240, 144, 120, 96, 72, 48, 24, 12, 8, 6, 4, 3, 2, 1];
/// The picture heights the stepper walks through.
pub const HEIGHTS: [u32; 7] = [480, 720, 1080, 1440, 2160, 3240, 4320];
/// A real game day is 60 in-game days a year, 24 hours each.
const HOURS_PER_YEAR: u32 = 1440;
/// A picture of a 250 by 250 map at Progress Renderer's 32 pixels a cell, unscaled.
const UNSCALED: u32 = 8000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    SmoothDaily,
    Detailed,
    HighQuality,
    LightOnDisk,
    /// Any field edited by hand.
    Custom,
}

impl Preset {
    pub const ALL: [Preset; 4] = [
        Preset::SmoothDaily,
        Preset::Detailed,
        Preset::HighQuality,
        Preset::LightOnDisk,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Preset::SmoothDaily => "smooth-daily",
            Preset::Detailed => "detailed",
            Preset::HighQuality => "high-quality",
            Preset::LightOnDisk => "light-on-disk",
            Preset::Custom => "custom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Preset::SmoothDaily => "Smooth daily",
            Preset::Detailed => "Detailed",
            Preset::HighQuality => "High quality",
            Preset::LightOnDisk => "Light on disk",
            Preset::Custom => "Custom",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Jpg,
    Png,
}

impl Format {
    fn name(self) -> &'static str {
        match self {
            Format::Jpg => "UnityJPG",
            Format::Png => "UnityPNG",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Jpg => "JPG",
            Format::Png => "PNG",
        }
    }
}

/// What setup would write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub preset: Preset,
    /// Into [`INTERVALS`].
    pub interval: usize,
    /// The hour rendered when the interval is a day or more, so the light is steady.
    pub time_of_day: u8,
    pub format: Format,
    pub quality: u8,
    /// Every picture is scaled to this height.
    pub height: u32,
    pub smooth: u8,
    pub folder: PathBuf,
}

impl Setup {
    /// A preset's fields, with pictures going to `folder`.
    pub fn of(preset: Preset, folder: PathBuf) -> Setup {
        // Smooth daily: a picture a day at 08h.
        let base = Setup {
            preset,
            interval: 7,
            time_of_day: 8,
            format: Format::Jpg,
            quality: 88,
            height: 1080,
            smooth: 10,
            folder,
        };
        match preset {
            Preset::SmoothDaily | Preset::Custom => base,
            Preset::Detailed => Setup {
                interval: 10,
                ..base
            },
            Preset::HighQuality => Setup {
                quality: 97,
                height: 2160,
                ..base
            },
            Preset::LightOnDisk => Setup {
                interval: 6,
                quality: 80,
                height: 720,
                smooth: 5,
                ..base
            },
        }
    }

    pub fn hours(&self) -> u32 {
        INTERVALS[self.interval.min(INTERVALS.len() - 1)]
    }

    pub fn frames_per_year(&self) -> u32 {
        HOURS_PER_YEAR / self.hours()
    }

    /// Sets one field from a player's text; any change turns the preset into Custom.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let value = value.trim();
        let number = |least: u32, most: u32| -> Result<u32, String> {
            value
                .parse::<u32>()
                .ok()
                .filter(|n| (least..=most).contains(n))
                .ok_or_else(|| tr!("Enter a number from {} to {}", least, most))
        };
        let mut next = self.clone();
        match key {
            "interval" => {
                let hours = number(1, 360)?;
                next.interval = INTERVALS
                    .iter()
                    .position(|h| *h == hours)
                    .ok_or_else(|| tr("Pictures can be taken every 360, 240, 144, 120, 96, 72, 48, 24, 12, 8, 6, 4, 3, 2 or 1 hours"))?;
            }
            "time_of_day" => next.time_of_day = number(0, 23)? as u8,
            "format" => {
                next.format = match value.to_ascii_lowercase().as_str() {
                    "jpg" | "jpeg" => Format::Jpg,
                    "png" => Format::Png,
                    _ => return Err(tr("The format is JPG or PNG").into()),
                }
            }
            "quality" => next.quality = number(1, 100)? as u8,
            "height" => next.height = number(144, 8192)?,
            "smooth" => next.smooth = number(0, 30)? as u8,
            _ => return Err(tr!("{} isn't a setting of the setup", format!("{key:?}"))),
        }
        if next != *self {
            next.preset = Preset::Custom;
            *self = next;
        }
        Ok(())
    }

    /// "Every 1 d at 08h · JPG 88 · 1080 px · smoothing 10".
    pub fn summary(&self) -> String {
        let mut parts = vec![tr!("Every {}", interval_said(self.hours()))];
        if self.hours() >= 24 {
            parts.push(tr!("at {}h", format!("{:02}", self.time_of_day)));
        }
        parts.push(match self.format {
            Format::Jpg => format!("JPG {}", self.quality),
            Format::Png => "PNG".into(),
        });
        parts.push(format!("{} px", self.height));
        parts.push(tr!("smoothing {}", self.smooth));
        parts.join(" · ")
    }

    /// The elements setup writes, in the order they are added to a file that lacks them.
    pub fn keys(&self) -> Vec<(&'static str, String)> {
        vec![
            ("whichInterval", self.interval.to_string()),
            ("timeOfDay", self.time_of_day.to_string()),
            ("encodingFormat", self.format.name().into()),
            ("JPGQuality", self.quality.to_string()),
            ("pixelsPerCell", "32".into()),
            ("scaleOutputImage", "true".into()),
            ("outputImageFixedHeight", self.height.to_string()),
            ("smoothRenderAreaSteps", self.smooth.to_string()),
            ("exportPath", self.folder.display().to_string()),
            ("createSubdirs", "true".into()),
            ("fileNamePattern", "DateTime".into()),
        ]
    }
}

/// "6 h", "1 d".
pub fn interval_said(hours: u32) -> String {
    match hours.is_multiple_of(24) {
        true => tr!("{} d", hours / 24),
        false => tr!("{} h", hours),
    }
}

/// What the file says now, for "this is what you have".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Current {
    pub interval: usize,
    pub format: Format,
    pub quality: u8,
    /// The scaled height, or `None` for the full size of the map.
    pub height: Option<u32>,
    pub export_path: Option<String>,
}

impl Current {
    pub fn hours(&self) -> u32 {
        INTERVALS[self.interval.min(INTERVALS.len() - 1)]
    }

    /// The setup's fields as the file has them (defaults for the keys it leaves out), for the
    /// estimate.
    pub fn as_setup(&self) -> Setup {
        Setup {
            preset: Preset::Custom,
            interval: self.interval,
            time_of_day: 8,
            format: self.format,
            quality: self.quality,
            height: self.height.unwrap_or(UNSCALED),
            smooth: 0,
            folder: PathBuf::new(),
        }
    }
}

/// The settings block's path in `doc`, or why it isn't one RimHub knows.
fn block(doc: &Doc) -> Result<&'static str, String> {
    let newer = || {
        tr("This Progress Renderer is newer than RimHub knows. Use Edit every setting instead")
            .to_string()
    };
    match doc.class() {
        Some(class) if class == CLASS && doc.find(BLOCK).is_some() => Ok(BLOCK),
        _ => Err(newer()),
    }
}

/// Reads the keys setup cares about; those the file leaves out are at Progress Renderer's
/// defaults.
pub fn read_current(bytes: &[u8]) -> Result<Current, String> {
    let doc = Doc::parse(bytes)?;
    let block = block(&doc)?;
    let value = |key: &str| {
        doc.find(&format!("{block}/{key}"))
            .map(|n| n.value.trim().to_owned())
    };
    let number = |key: &str| value(key).and_then(|v| v.parse::<u32>().ok());
    let scaled = value("scaleOutputImage").is_some_and(|v| v.eq_ignore_ascii_case("true"));
    Ok(Current {
        interval: number("whichInterval")
            .map_or(7, |i| i as usize)
            .min(INTERVALS.len() - 1),
        format: match value("encodingFormat").as_deref() {
            Some("UnityPNG") => Format::Png,
            _ => Format::Jpg,
        },
        quality: number("JPGQuality").map_or(93, |q| q.clamp(1, 100) as u8),
        height: scaled.then(|| number("outputImageFixedHeight").unwrap_or(1024)),
        export_path: value("exportPath").filter(|p| !p.is_empty()),
    })
}

/// A new file: byte-order mark, Windows line endings and tab indents, as the game writes one,
/// with the settings added to it the way they are added to any other file.
fn template() -> Vec<u8> {
    let mut bytes = b"\xEF\xBB\xBF".to_vec();
    bytes.extend_from_slice(
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<SettingsBlock>\r\n\t<ModSettings Class=\"{CLASS}\">\r\n\t</ModSettings>\r\n</SettingsBlock>"
        )
        .as_bytes(),
    );
    bytes
}

/// The bytes the file becomes: `existing` with every setup key set (edited where present,
/// inserted where missing; anything else, `renderModdedFog` and `migrated*` included, keeps its
/// bytes), or a new file when there is none.
pub fn edit(existing: Option<&[u8]>, setup: &Setup) -> Result<Vec<u8>, String> {
    let mut doc = Doc::parse(&existing.map_or_else(template, <[u8]>::to_vec))?;
    let block = block(&doc)?;
    for (key, value) in setup.keys() {
        let path = format!("{block}/{key}");
        doc = match doc.find(&path) {
            Some(_) => doc.set(&path, &value)?,
            None => doc.insert_child(block, key, &value)?,
        };
    }
    Ok(doc.render())
}

/// How a size guess is made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Basis {
    /// Width over height, from the player's last pictures or 1:1.
    Aspect(f32),
    /// The median size of the newest pictures, which replaces the guess.
    #[cfg_attr(not(test), allow(dead_code))]
    Frames(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Estimate {
    pub per_frame: u64,
    pub frames_per_year: u32,
    pub per_year: u64,
    pub ten_years: u64,
}

/// Bytes per pixel of a picture: measured on real JPGs (0.29 at the quality Progress Renderer
/// starts with), PNG about five times that.
fn bytes_per_pixel(setup: &Setup) -> f64 {
    match (setup.format, setup.quality) {
        (Format::Png, _) => 1.6,
        (_, 0..=85) => 0.20,
        (_, 86..=93) => 0.29,
        _ => 0.35,
    }
}

pub fn estimate(setup: &Setup, basis: Basis) -> Estimate {
    let per_frame = match basis {
        Basis::Frames(median) => median,
        Basis::Aspect(aspect) => {
            let height = f64::from(setup.height);
            let width = (height * f64::from(aspect.clamp(0.25, 4.0))).round();
            (width * height * bytes_per_pixel(setup)).round() as u64
        }
    };
    let frames_per_year = setup.frames_per_year();
    let per_year = per_frame * u64::from(frames_per_year);
    Estimate {
        per_frame,
        frames_per_year,
        per_year,
        ten_years: per_year * 10,
    }
}

/// The folder frames go to unless the player picks another: RimHub's own.
pub fn default_folder(own: Option<&Path>) -> PathBuf {
    own.map_or_else(
        || PathBuf::from("RimHub").join("timelapse").join("frames"),
        |own| own.join("timelapse").join("frames"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        PathBuf::from("/data/RimHub/timelapse/frames")
    }

    /// A file as T0 found a real one: byte-order mark, CRLF, tabs, six keys.
    fn six_keys() -> Vec<u8> {
        let mut bytes = b"\xEF\xBB\xBF".to_vec();
        bytes.extend_from_slice(
            concat!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n",
                "<SettingsBlock>\r\n",
                "\t<ModSettings Class=\"ProgressRenderer.PrModSettings\">\r\n",
                "\t\t<renderModdedFog>true</renderModdedFog>\r\n",
                "\t\t<exportPath>C:\\Pictures\\Greenhaven</exportPath>\r\n",
                "\t\t<createSubdirs>true</createSubdirs>\r\n",
                "\t\t<useMapNameInstead>true</useMapNameInstead>\r\n",
                "\t\t<migratedOutputImageSettings>true</migratedOutputImageSettings>\r\n",
                "\t\t<migratedInterval>true</migratedInterval>\r\n",
                "\t</ModSettings>\r\n",
                "</SettingsBlock>"
            )
            .as_bytes(),
        );
        bytes
    }

    fn smooth() -> Setup {
        Setup::of(Preset::SmoothDaily, folder())
    }

    #[test]
    fn a_missing_file_becomes_a_template_the_settings_parser_reads_back() {
        let bytes = edit(None, &smooth()).unwrap();
        assert!(bytes.starts_with(b"\xEF\xBB\xBF<?xml"), "byte-order mark");
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains("\r\n\t\t<JPGQuality>88</JPGQuality>\r\n"));
        assert!(!text.replace("\r\n", "").contains('\n'), "only CRLF");
        let doc = Doc::parse(&bytes).unwrap();
        assert_eq!(doc.class().as_deref(), Some(CLASS));
        let current = read_current(&bytes).unwrap();
        assert_eq!(current.hours(), 24);
        assert_eq!(current.quality, 88);
        assert_eq!(current.height, Some(1080));
        assert_eq!(
            current.export_path.as_deref(),
            Some("/data/RimHub/timelapse/frames")
        );
        // Doing it again changes nothing.
        assert_eq!(edit(Some(&bytes), &smooth()).unwrap(), bytes);
    }

    #[test]
    fn missing_keys_are_inserted_in_the_files_own_form_and_the_rest_keeps_its_bytes() {
        let before = six_keys();
        let after = edit(Some(&before), &smooth()).unwrap();
        let (a, b) = (
            String::from_utf8(before).unwrap(),
            String::from_utf8(after.clone()).unwrap(),
        );
        assert!(b.starts_with('\u{feff}'), "byte-order mark kept");
        assert!(!b.replace("\r\n", "").contains('\n'), "CRLF everywhere");
        // Every inserted line is a tab-indented element like its neighbours.
        let inserted = "\t\t<whichInterval>7</whichInterval>\r\n";
        assert!(b.contains(inserted));
        // Unknown and migrated keys, and the lines of keys setup didn't touch, are the same.
        for kept in [
            "\t\t<renderModdedFog>true</renderModdedFog>\r\n",
            "\t\t<useMapNameInstead>true</useMapNameInstead>\r\n",
            "\t\t<migratedOutputImageSettings>true</migratedOutputImageSettings>\r\n",
            "\t\t<migratedInterval>true</migratedInterval>\r\n",
        ] {
            assert!(a.contains(kept) && b.contains(kept), "{kept}");
        }
        // exportPath was edited in place, createSubdirs was already as asked, the end is intact.
        assert!(b.contains("<exportPath>/data/RimHub/timelapse/frames</exportPath>"));
        assert_eq!(b.matches("<createSubdirs>").count(), 1);
        assert!(b.ends_with("\t</ModSettings>\r\n</SettingsBlock>"));
        // Setting back the old folder is the only difference from the original in that line.
        let current = read_current(&after).unwrap();
        assert_eq!(current.interval, 7);
        assert_eq!(current.format, Format::Jpg);
        let doc = Doc::parse(&after).unwrap();
        assert_eq!(
            doc.find("SettingsBlock/ModSettings/smoothRenderAreaSteps")
                .unwrap()
                .value,
            "10"
        );
    }

    #[test]
    fn a_plain_lf_file_gets_lf_lines_and_its_own_indent() {
        let lf = "<SettingsBlock>\n  <ModSettings Class=\"ProgressRenderer.PrModSettings\">\n    <exportPath>x</exportPath>\n  </ModSettings>\n</SettingsBlock>\n";
        let out = String::from_utf8(edit(Some(lf.as_bytes()), &smooth()).unwrap()).unwrap();
        assert!(!out.contains('\r') && !out.contains('\t'));
        assert!(out.contains("\n    <timeOfDay>8</timeOfDay>\n"));
        assert!(out.ends_with("  </ModSettings>\n</SettingsBlock>\n"));
    }

    #[test]
    fn an_empty_block_gets_its_keys_and_another_class_is_refused() {
        let empty = b"<SettingsBlock>\n\t<ModSettings Class=\"ProgressRenderer.PrModSettings\" />\n</SettingsBlock>";
        let out = edit(Some(empty), &smooth()).unwrap();
        assert!(read_current(&out).is_ok());
        let other = b"<SettingsBlock><ModSettings Class=\"ProgressRenderer.NewerSettings\"><a>1</a></ModSettings></SettingsBlock>";
        let why = edit(Some(other), &smooth()).unwrap_err();
        assert!(why.contains("newer than RimHub knows"), "{why}");
        assert!(edit(Some(b"not xml"), &smooth()).is_err());
    }

    #[test]
    fn presets_follow_the_design_and_any_edit_makes_them_custom() {
        let p = |preset| Setup::of(preset, folder());
        assert_eq!(p(Preset::SmoothDaily).hours(), 24);
        assert_eq!(p(Preset::Detailed).hours(), 6);
        assert_eq!(p(Preset::Detailed).frames_per_year(), 240);
        assert_eq!(
            (
                p(Preset::HighQuality).quality,
                p(Preset::HighQuality).height
            ),
            (97, 2160)
        );
        assert_eq!(p(Preset::LightOnDisk).hours(), 48);
        assert_eq!(p(Preset::LightOnDisk).frames_per_year(), 30);
        let mut s = smooth();
        s.set("quality", "88").unwrap();
        assert_eq!(s.preset, Preset::SmoothDaily, "no change, no Custom");
        s.set("quality", "70").unwrap();
        assert_eq!(s.preset, Preset::Custom);
        assert!(s.set("quality", "0").is_err());
        assert!(s.set("quality", "101").is_err());
        assert!(s.set("interval", "5").is_err());
        assert!(s.set("smooth", "31").is_err());
        assert!(s.set("time_of_day", "24").is_err());
        assert!(s.set("format", "gif").is_err());
        assert!(s.set("colour", "1").is_err());
        s.set("interval", "6").unwrap();
        assert_eq!(s.frames_per_year(), 240);
        s.set("format", "PNG").unwrap();
        assert_eq!(s.format, Format::Png);
    }

    #[test]
    fn the_estimate_follows_each_preset() {
        let mb = |bytes: u64| bytes as f64 / 1e6;
        let guess = |preset| estimate(&Setup::of(preset, folder()), Basis::Aspect(1.0));
        let smooth = guess(Preset::SmoothDaily);
        assert_eq!(smooth.frames_per_year, 60);
        assert!(
            (0.3..0.45).contains(&mb(smooth.per_frame)),
            "{}",
            mb(smooth.per_frame)
        );
        assert!((20.0..27.0).contains(&mb(smooth.per_year)));
        assert_eq!(smooth.ten_years, smooth.per_year * 10);
        let detailed = guess(Preset::Detailed);
        assert_eq!(detailed.frames_per_year, 240);
        assert!((80.0..110.0).contains(&mb(detailed.per_year)));
        let high = guess(Preset::HighQuality);
        assert!(
            (90.0..125.0).contains(&mb(high.per_year)),
            "{}",
            mb(high.per_year)
        );
        let light = guess(Preset::LightOnDisk);
        assert_eq!(light.frames_per_year, 30);
        assert!(
            (2.5..5.5).contains(&mb(light.per_year)),
            "{}",
            mb(light.per_year)
        );
        // A wide picture costs more than a square one.
        let wide = estimate(&smooth_setup(), Basis::Aspect(2.0));
        assert!(wide.per_frame > smooth.per_frame);
    }

    fn smooth_setup() -> Setup {
        smooth()
    }

    #[test]
    fn the_estimate_uses_the_players_own_frames_when_there_are_some() {
        let own = estimate(&smooth(), Basis::Frames(2_000_000));
        assert_eq!(own.per_frame, 2_000_000);
        assert_eq!(own.per_year, 120_000_000);
    }

    #[test]
    fn what_the_file_has_now_is_estimated_too() {
        // Progress Renderer's own defaults: unscaled 8000 by 8000 at quality 93, one a day.
        let current = read_current(&six_keys()).unwrap();
        assert_eq!(current.height, None);
        let estimate = estimate(&current.as_setup(), Basis::Aspect(1.0));
        let gb = estimate.per_year as f64 / 1e9;
        assert!((1.0..1.3).contains(&gb), "about 1 GB a year: {gb}");
    }

    #[test]
    fn the_default_folder_is_inside_rimhubs_own() {
        let own = PathBuf::from("/data/RimHub");
        assert_eq!(
            default_folder(Some(&own)),
            own.join("timelapse").join("frames")
        );
    }
}
