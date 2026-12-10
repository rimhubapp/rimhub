//! A mod's own defaults for its settings, read from the mod's DLL (see `dll`), so the editor can
//! show what a setting starts as, mark the ones that were changed, and reset one.
//!
//! Reading touches the disk, so the open file's mod is read on a thread (`sync`, landed by
//! `poll`) and kept per mod folder and class. A mod with no readable DLL, or whose DLL doesn't
//! have the class, simply has no defaults: nothing is shown and nothing is reported.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use rimstack_core::rimworld::loadfolders;

use super::dll::{self, Field, Ty, Value};
use super::keyed::{self, Origin};
use crate::app::App;
use crate::language::tr;

/// A DLL over this isn't read.
const MOST_DLL_BYTES: u64 = 64 << 20;
/// DLLs tried for one mod.
const MOST_DLLS: usize = 50;
/// Mods kept in the cache.
const MOST_CACHED: usize = 64;

/// The defaults of one settings class, by Scribe key.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Defaults {
    by_name: HashMap<String, Value>,
}

impl Defaults {
    pub fn from_fields(fields: Vec<Field>) -> Defaults {
        let by_name = fields
            .into_iter()
            .filter(|f| !matches!(f.ty, Ty::List(_) | Ty::Other(_)))
            .filter_map(|f| match f.default? {
                Value::Null => None,
                value => Some((f.name, value)),
            })
            .collect();
        Defaults { by_name }
    }

    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.by_name.get(name)
    }
}

/// A float without the noise of its storage (`0.25`, `2`), at most six places.
fn trimmed(f: f64) -> String {
    let text = format!("{f:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    match text {
        "" | "-0" => "0".to_owned(),
        text => text.to_owned(),
    }
}

/// The text an edit sets a field to for this default.
pub fn as_text(value: &Value) -> String {
    match value {
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Int(n) => n.to_string(),
        Value::Float(f) => trimmed(*f),
        Value::String(s) | Value::Enum(s) => s.clone(),
        Value::Null => String::new(),
    }
}

/// The default as the editor says it.
pub fn said(value: &Value) -> String {
    match value {
        Value::Bool(true) => tr("On").into(),
        Value::Bool(false) => tr("Off").into(),
        Value::String(s) if s.is_empty() => tr("(empty)").into(),
        other => as_text(other).chars().take(80).collect(),
    }
}

/// Whether a saved value is the default: numbers numerically, `True` and `true` alike.
pub fn is_default(saved: &str, value: &Value) -> bool {
    let saved = saved.trim();
    match value {
        Value::Bool(b) => saved.eq_ignore_ascii_case(if *b { "true" } else { "false" }),
        Value::Int(n) => match saved.parse::<i64>() {
            Ok(v) => v == *n,
            Err(_) => saved.parse::<f64>().is_ok_and(|v| near(v, *n as f64)),
        },
        Value::Float(f) => saved.parse::<f64>().is_ok_and(|v| near(v, *f)),
        Value::String(s) | Value::Enum(s) => saved == s,
        Value::Null => false,
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * b.abs().max(1.0)
}

/// The defaults of `class` from the first of the mod's DLLs that has it.
pub fn read_mod(root: &Path, game_version: &str, class: &str) -> Defaults {
    let mut tried = 0;
    for dir in loadfolders::every_folder(root, game_version) {
        let Ok(read) = std::fs::read_dir(dir.join("Assemblies")) else {
            continue;
        };
        let mut dlls: Vec<_> = read
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll")))
            .collect();
        dlls.sort();
        for path in dlls {
            if tried >= MOST_DLLS {
                return Defaults::default();
            }
            tried += 1;
            let small = std::fs::metadata(&path).is_ok_and(|m| m.len() <= MOST_DLL_BYTES);
            let Some(bytes) = small.then(|| std::fs::read(&path).ok()).flatten() else {
                continue;
            };
            if let Ok(fields) = dll::defaults(&bytes, class) {
                return Defaults::from_fields(fields);
            }
        }
    }
    Defaults::default()
}

/// Made-up defaults for a made-up mod: one setting left alone, one changed, one without any.
fn made_up() -> Defaults {
    let field = |name: &str, ty, default| Field {
        name: name.to_owned(),
        field: name.to_owned(),
        ty,
        default: Some(default),
    };
    Defaults::from_fields(vec![
        field("steelCostFactor", Ty::Float, Value::Float(1.0)),
        field("showLetters", Ty::Bool, Value::Bool(true)),
        field("alertSound", Ty::String, Value::String("Quiet".into())),
    ])
}

fn read(origin: &Origin, class: &str) -> Defaults {
    match origin {
        Origin::Folder(dir, version) => read_mod(dir, version, class),
        Origin::MadeUp(_) => made_up(),
    }
}

type Key = (String, String);

/// The defaults of the file on show, and what's being read.
#[derive(Default)]
pub struct Slot {
    cache: HashMap<Key, Arc<Defaults>>,
    /// The file, the key it was read for, and what was read.
    current: Option<(String, Key, Arc<Defaults>)>,
    loading: Option<(String, Key, Receiver<Arc<Defaults>>)>,
    /// Bumped when the defaults change, so rows are worked out again.
    pub rev: u64,
}

impl Slot {
    /// The defaults for the file on show, when there are any.
    pub fn of(&self, file: &str) -> Option<&Defaults> {
        let (name, _, found) = self.current.as_ref()?;
        (name == file && !found.is_empty()).then_some(&**found)
    }

    fn set(&mut self, file: String, key: Key, found: Arc<Defaults>) {
        if self.cache.len() >= MOST_CACHED {
            self.cache.clear();
        }
        self.cache.insert(key.clone(), found.clone());
        self.current = Some((file, key, found));
        self.rev += 1;
    }
}

/// Starts reading the defaults of the file on show, if they aren't read; true when it changed.
pub fn sync(app: &mut App) -> bool {
    let Some(view) = app.mod_settings.view.as_ref() else {
        return false;
    };
    let file = view.file.clone();
    let class = view.doc.as_ref().ok().and_then(|d| d.class());
    let origin = class.as_ref().and_then(|_| keyed::origin(app, &file));
    let (Some(class), Some(origin)) = (class, origin) else {
        let slot = &mut app.mod_settings.defaults;
        let had = slot.current.take().is_some();
        slot.loading = None;
        slot.rev += had as u64;
        app.mod_settings.edit_rev += had as u64;
        return had;
    };
    let key: Key = (origin.key(), class.clone());
    let slot = &mut app.mod_settings.defaults;
    let same = |k: &Key, f: &str| *k == key && f == file;
    if slot.current.as_ref().is_some_and(|(f, k, _)| same(k, f))
        || slot.loading.as_ref().is_some_and(|(f, k, _)| same(k, f))
    {
        return false;
    }
    if let Some(found) = slot.cache.get(&key).cloned() {
        slot.loading = None;
        slot.set(file, key, found);
        app.mod_settings.edit_rev += 1;
        return true;
    }
    let work = move || Arc::new(read(&origin, &class));
    match app.waker.clone() {
        Some(wake) => {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(work());
                wake();
            });
            app.mod_settings.defaults.loading = Some((file, key, rx));
            false
        }
        None => {
            app.mod_settings.defaults.set(file, key, work());
            app.mod_settings.edit_rev += 1;
            true
        }
    }
}

/// Lands finished reading; true when the defaults changed.
pub fn poll(app: &mut App) -> bool {
    let slot = &mut app.mod_settings.defaults;
    let Some((_, _, rx)) = &slot.loading else {
        return false;
    };
    let Ok(found) = rx.try_recv() else {
        return false;
    };
    let (file, key, _) = slot.loading.take().expect("just seen");
    slot.set(file, key, found);
    // The rows are worked out again with them.
    app.mod_settings.edit_rev += 1;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<u8> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/settings_dll/Fixture.dll"
        ))
        .unwrap()
    }

    fn mod_with(dll: &[u8]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Assemblies")).unwrap();
        std::fs::write(dir.path().join("Assemblies/Fixture.dll"), dll).unwrap();
        dir
    }

    #[test]
    fn a_mods_dll_gives_defaults_by_scribe_key() {
        let dir = mod_with(&fixture());
        let found = read_mod(dir.path(), "1.5", "Fixture.MadeUpSettings");
        assert_eq!(found.get("maxRaid"), Some(&Value::Int(12)));
        assert_eq!(found.get("enabled"), Some(&Value::Bool(true)));
        // The Scribe key, not the C# field's name.
        assert_eq!(found.get("offsetKey"), Some(&Value::Int(-5)));
        assert!(found.get("offset").is_none());
        // Lists and nulls say nothing.
        assert!(found.get("tags").is_none());
        assert!(found.get("nickname").is_none());
        // A class the DLL doesn't have.
        assert!(read_mod(dir.path(), "1.5", "Fixture.Nothing").is_empty());
    }

    #[test]
    fn a_dll_in_a_load_folder_is_read_and_garbage_gives_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("1.5/Assemblies")).unwrap();
        std::fs::write(dir.path().join("1.5/Assemblies/Fixture.dll"), fixture()).unwrap();
        let found = read_mod(dir.path(), "1.5", "Fixture.MadeUpSettings");
        assert_eq!(found.get("chance"), Some(&Value::Float(0.25)));

        let bad = mod_with(b"MZ this is not a .NET assembly");
        assert!(read_mod(bad.path(), "1.5", "Fixture.MadeUpSettings").is_empty());
        let none = tempfile::tempdir().unwrap();
        assert!(read_mod(none.path(), "1.5", "Fixture.MadeUpSettings").is_empty());
    }

    #[test]
    fn saved_values_are_compared_by_type() {
        assert!(is_default("2", &Value::Float(2.0)));
        assert!(is_default("2.0", &Value::Int(2)));
        assert!(is_default("0.25", &Value::Float(0.25)));
        assert!(!is_default("0.5", &Value::Float(0.25)));
        assert!(is_default("true", &Value::Bool(true)));
        assert!(is_default("TRUE", &Value::Bool(true)));
        assert!(!is_default("False", &Value::Bool(true)));
        assert!(is_default("Normal", &Value::Enum("Normal".into())));
        assert!(!is_default("abc", &Value::Int(3)));
        assert_eq!(said(&Value::Bool(false)), "Off");
        assert_eq!(said(&Value::Float(0.250000001)), "0.25");
        assert_eq!(said(&Value::Float(2.0)), "2");
        assert_eq!(as_text(&Value::Bool(true)), "True");
    }
}
