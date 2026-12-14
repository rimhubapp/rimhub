use super::*;
use crate::mod_settings::write::sha256;

const XML: &[u8] = b"<SettingsBlock>\r\n\t<a>1</a>\r\n</SettingsBlock>";
const FILE: &str = "Mod_MadeUpFolder_Settings.xml";

fn manifest_with(settings: Vec<SettingEntry>) -> Manifest {
    Manifest {
        format: FORMAT.into(),
        format_version: VERSION,
        name: "Made-up pack".into(),
        made_with: "RimHub 0.0.0".into(),
        game_version: "1.6.4871 rev598".into(),
        mods: vec![
            ModEntry {
                package_id: "madeup.one".into(),
                name: "One".into(),
                source: Source::Workshop {
                    id: "2009463077".into(),
                },
                version: Some("1.2".into()),
                active_index: 0,
            },
            ModEntry {
                package_id: "madeup.two".into(),
                name: "Two".into(),
                source: Source::Git {
                    url: "https://example.com/madeup/two".into(),
                },
                version: None,
                active_index: 1,
            },
            ModEntry {
                package_id: "madeup.three".into(),
                name: "Three".into(),
                source: Source::Local,
                version: None,
                active_index: 2,
            },
        ],
        settings,
    }
}

fn entry(file: &str, bytes: &[u8]) -> SettingEntry {
    SettingEntry {
        file: file.into(),
        package_id: "madeup.one".into(),
        folder: Some("MadeUpFolder".into()),
        sha256: sha256(bytes),
        bytes: bytes.len() as u64,
    }
}

fn pack() -> Pack {
    Pack::new(
        manifest_with(vec![entry(FILE, XML)]),
        vec![XML.to_vec()],
        vec![
            "madeup.one".into(),
            "madeup.two".into(),
            "madeup.three".into(),
        ],
    )
}

/// A zip with exactly these entries, deflated.
fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    build(entries, zip::CompressionMethod::Deflated, None)
}

fn build(entries: &[(&str, &[u8])], how: zip::CompressionMethod, mode: Option<u32>) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut options = zip::write::SimpleFileOptions::default().compression_method(how);
    if let Some(mode) = mode {
        options = options.unix_permissions(mode);
    }
    for (name, bytes) in entries {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn manifest_json(settings: Vec<SettingEntry>) -> Vec<u8> {
    serde_json::to_vec(&manifest_with(settings)).unwrap()
}

fn list_bytes() -> Vec<u8> {
    list_xml("1.6", &pack().ids).into_bytes()
}

/// The pieces of a good pack, with one of them swapped for the hostile one by each test.
fn good_entries() -> Vec<(String, Vec<u8>)> {
    vec![
        (MANIFEST.into(), manifest_json(vec![entry(FILE, XML)])),
        (LIST.into(), list_bytes()),
        (format!("settings/{FILE}"), XML.to_vec()),
    ]
}

fn zip_entries(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let borrowed: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    zip_of(&borrowed)
}

fn refused(bytes: &[u8]) -> String {
    read(bytes).expect_err("this pack must be refused")
}

#[test]
fn a_pack_round_trips_with_its_list_sources_and_settings() {
    let made = pack();
    let again = read(&write(&made).unwrap()).unwrap();
    assert_eq!(again, made);
    assert_eq!(again.files[0], XML, "byte for byte, line endings and all");
    assert_eq!(
        again.manifest.mods[1].source,
        Source::Git {
            url: "https://example.com/madeup/two".into()
        }
    );
    assert!(good_entries().len() == 3 && read(&zip_entries(&good_entries())).is_ok());
}

#[test]
fn a_settings_only_pack_and_a_list_only_pack_both_read() {
    let mut only_settings = pack();
    only_settings.manifest.mods.clear();
    only_settings.ids.clear();
    let bytes = write(&only_settings).unwrap();
    let again = read(&bytes).unwrap();
    assert!(again.ids.is_empty() && again.files.len() == 1);

    let mut only_list = pack();
    only_list.manifest.settings.clear();
    only_list.files.clear();
    let again = read(&write(&only_list).unwrap()).unwrap();
    assert_eq!(again.ids.len(), 3);
    assert!(again.files.is_empty());
}

#[test]
fn the_manifest_names_only_what_the_game_could_keep() {
    // The writer refuses a name the write path would.
    for bad in [
        "Prefs.xml",
        "KeyPrefs.xml",
        "ModsConfig.xml",
        "..\\Mod_a_B.xml",
        "notes.txt",
    ] {
        let mut made = pack();
        made.manifest.settings[0].file = bad.into();
        assert!(write(&made).is_err(), "{bad}");
    }
}

#[test]
fn hostile_entry_names_are_refused() {
    for name in [
        "settings/../Mod_a_B.xml",
        "../manifest.json",
        "/settings/Mod_a_B.xml",
        "settings\\Mod_a_B.xml",
        "C:/Mod_a_B.xml",
        "settings/C:Mod_a_B.xml",
        "settings/sub/Mod_a_B.xml",
        "settings/",
        "settings/Mod_a_B.xml/",
        "settings/Prefs.xml",
        "settings/KeyPrefs.xml",
        "settings/ModsConfig.xml",
        "settings/notes.txt",
        "settings/Mod_a_B.xml.exe",
        "Mod_a_B.xml",
        "extra.txt",
        "Manifest.json",
        "settings//Mod_a_B.xml",
    ] {
        let mut entries = good_entries();
        entries.push((name.into(), b"<x/>".to_vec()));
        let why = refused(&zip_entries(&entries));
        assert!(!why.is_empty(), "{name}");
    }
}

#[test]
fn two_names_alike_ignoring_case_are_refused() {
    let mut entries = good_entries();
    entries.push((format!("settings/{}", FILE.to_lowercase()), XML.to_vec()));
    assert!(refused(&zip_entries(&entries)).contains("two entries"));
}

#[test]
fn a_symlink_entry_is_refused() {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(MANIFEST, options).unwrap();
    zip.write_all(&manifest_json(vec![])).unwrap();
    zip.add_symlink("settings/Mod_a_B.xml", "/etc/passwd", options)
        .unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    assert!(refused(&bytes).contains("plain file"));
}

#[test]
fn an_entry_over_4_mib_is_refused_however_it_is_stored() {
    let big = vec![b' '; MOST_ENTRY as usize + 1];
    let mut entries = good_entries();
    entries[2].1 = big.clone();
    // Stored: no ratio to catch it, only the size.
    let stored = build(
        &[(MANIFEST, &entries[0].1), (&entries[2].0, &big)],
        zip::CompressionMethod::Stored,
        None,
    );
    assert!(refused(&stored).contains("too large"));
}

#[test]
fn a_zip_bomb_is_refused_by_its_ratio() {
    // 3 MiB of one byte inflates from a few KiB: far beyond 100 to 1.
    let bomb = vec![0u8; 3 * 1024 * 1024];
    let mut entries = good_entries();
    entries[2].1 = bomb;
    let why = refused(&zip_entries(&entries));
    assert!(why.contains("compressed far more"), "{why}");
}

#[test]
fn more_than_a_total_of_64_mib_is_refused() {
    // 17 stored entries of 4 MiB: over the total, and over the file's own limit.
    let block = vec![7u8; MOST_ENTRY as usize];
    let mut entries: Vec<(String, Vec<u8>)> = vec![(MANIFEST.into(), manifest_json(vec![]))];
    for n in 0..17 {
        entries.push((format!("settings/Mod_m{n}_Settings.xml"), block.clone()));
    }
    let borrowed: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    let bytes = build(&borrowed, zip::CompressionMethod::Stored, None);
    assert!(read(&bytes).is_err());
}

#[test]
fn more_than_2000_entries_are_refused() {
    let mut entries = good_entries();
    for n in 0..2000 {
        entries.push((format!("settings/Mod_m{n}_Settings.xml"), b"<a/>".to_vec()));
    }
    assert!(refused(&zip_entries(&entries)).contains("too many"));
}

#[test]
fn a_changed_hash_a_missing_file_and_an_unlisted_file_are_refused() {
    // The file isn't what the manifest hashed.
    let mut entries = good_entries();
    entries[2].1 = b"<SettingsBlock>changed</SettingsBlock>".to_vec();
    assert!(refused(&zip_entries(&entries)).contains("isn't what the manifest says"));
    // Listed, but not in the zip.
    let mut entries = good_entries();
    entries.pop();
    assert!(refused(&zip_entries(&entries)).contains("lacks"));
    // In the zip, but not listed.
    let mut entries = good_entries();
    entries.push(("settings/Mod_other_Settings.xml".into(), b"<a/>".to_vec()));
    assert!(refused(&zip_entries(&entries)).contains("doesn't list"));
    // No manifest at all.
    let mut entries = good_entries();
    entries.remove(0);
    assert!(refused(&zip_entries(&entries)).contains("no manifest"));
    // Not a zip.
    assert!(read(b"not a zip at all").is_err());
}

#[test]
fn a_newer_format_and_another_format_are_refused_clearly() {
    let mut json: Value = serde_json::from_slice(&manifest_json(vec![entry(FILE, XML)])).unwrap();
    json["format_version"] = 2.into();
    // A newer shape the reader couldn't parse still gets the clear message.
    json["something_new"] = true.into();
    json.as_object_mut().unwrap().remove("mods");
    let mut entries = good_entries();
    entries[0].1 = serde_json::to_vec(&json).unwrap();
    assert!(refused(&zip_entries(&entries)).contains("newer RimHub"));

    json["format_version"] = 1.into();
    json["format"] = "something-else".into();
    entries[0].1 = serde_json::to_vec(&json).unwrap();
    assert!(refused(&zip_entries(&entries)).contains("isn't a RimHub modpack"));
}

#[test]
fn a_hostile_list_is_refused() {
    for (what, bytes) in [
        (
            "a DTD",
            b"<?xml version=\"1.0\"?><!DOCTYPE d [<!ENTITY a \"aaaa\">]><ModsConfigData><activeMods><li>&a;</li></activeMods></ModsConfigData>".to_vec(),
        ),
        ("not xml", b"just text".to_vec()),
        ("another root", b"<Other/>".to_vec()),
        ("no mods", b"<ModsConfigData><version>1</version></ModsConfigData>".to_vec()),
        ("over 4 MiB", {
            let mut big = b"<ModsConfigData><activeMods>".to_vec();
            big.extend(std::iter::repeat_n(b' ', MOST_ENTRY as usize));
            big.extend_from_slice(b"</activeMods></ModsConfigData>");
            big
        }),
    ] {
        let mut entries = good_entries();
        entries[1].1 = bytes;
        // The big one is stored so only its size can stop it.
        let packed = if what == "over 4 MiB" {
            build(
                &entries
                    .iter()
                    .map(|(n, b)| (n.as_str(), b.as_slice()))
                    .collect::<Vec<_>>(),
                zip::CompressionMethod::Stored,
                None,
            )
        } else {
            zip_entries(&entries)
        };
        assert!(read(&packed).is_err(), "{what}");
    }
    // A pack with mods and no list is refused too.
    let mut entries = good_entries();
    entries.remove(1);
    assert!(refused(&zip_entries(&entries)).contains("no list.xml"));
}

#[test]
fn list_xml_reads_what_it_writes_and_what_the_game_writes() {
    let ids = vec!["a.b".to_owned(), "x&y.<z>".to_owned()];
    let (version, again) = parse_list(list_xml("1.6.4871 rev598", &ids).as_bytes()).unwrap();
    assert_eq!((version.as_str(), again), ("1.6.4871 rev598", ids));
    let game = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ModsConfigData>\n<version>1.5.4297 rev1114</version>\n<activeMods>\n<li>ludeon.rimworld</li>\n</activeMods>\n<knownExpansions><li>x</li></knownExpansions>\n</ModsConfigData>";
    assert_eq!(parse_list(game.as_bytes()).unwrap().1, ["ludeon.rimworld"]);
}

#[test]
fn manifest_and_list_must_agree_on_unique_positions_and_packages() {
    let mut p = pack();
    p.ids.swap(0, 1);
    assert!(write(&p).is_err());
    let mut entries = good_entries();
    entries.iter_mut().find(|(n, _)| n == LIST).unwrap().1 = list_xml("1.6", &p.ids).into_bytes();
    assert!(read(&zip_entries(&entries)).is_err());
    let mut p = pack();
    p.manifest.mods[1].active_index = 0;
    assert!(write(&p).is_err());
    let mut p = pack();
    p.ids[1] = "MadeUp.ONE".into();
    p.manifest.mods[1].package_id = p.ids[1].clone();
    assert!(write(&p).is_err());
}
