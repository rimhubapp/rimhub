use super::*;

/// Made-up files shaped like the game's `Scribe` output. Kept here, not on disk, so the byte
/// order mark and the line endings survive however git converts checked-out files.
fn fixtures() -> Vec<(&'static str, Vec<u8>)> {
    let lf = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<SettingsBlock>\n\t<ModSettings Class=\"MadeUp.Settings\">\n\t\t<maxPawnsPerRaid>12</maxPawnsPerRaid>\n\t\t<steelCostFactor>1.250</steelCostFactor>\n\t\t<showLetters>True</showLetters>\n\t\t<quiet>false</quiet>\n\t\t<alertSound>Quiet</alertSound>\n\t\t<note>Fish &amp; chips &lt;3 &gt;</note>\n\t\t<empty />\n\t\t<blank></blank>\n\t\t<wrapped><![CDATA[raw <b>text</b>]]></wrapped>\n\t\t<!-- a comment -->\n\t\t<disabledDefs>\n\t\t\t<li>Gun</li>\n\t\t\t<!-- inside the list -->\n\t\t\t<li>Axe</li>\n\t\t</disabledDefs>\n\t\t<limits>\n\t\t\t<keys><li>Wood</li><li>Steel</li></keys>\n\t\t\t<values><li>10</li><li>2.5</li></values>\n\t\t</limits>\n\t\t<perDef>\n\t\t\t<li>\n\t\t\t\t<defName>Thing0</defName>\n\t\t\t\t<allowed>True</allowed>\n\t\t\t</li>\n\t\t\t<li>\n\t\t\t\t<defName>Thing1</defName>\n\t\t\t\t<allowed>False</allowed>\n\t\t\t</li>\n\t\t</perDef>\n\t</ModSettings>\n</SettingsBlock>\n";
    let crlf = "<SettingsBlock>\r\n  <ModSettings Class=\"MadeUp.Other\" extra='1'>\r\n    <level>-3</level>\r\n    <ratio>0.5</ratio>\r\n    <name>Made up</name>\r\n    <on>TRUE</on>\r\n    <c d=\"1\"/>\r\n  </ModSettings>\r\n</SettingsBlock>";
    let mut bom = b"\xEF\xBB\xBF".to_vec();
    bom.extend_from_slice(crlf.as_bytes());
    vec![
        ("lf", lf.as_bytes().to_vec()),
        ("bom-crlf", bom),
        ("crlf-plain", crlf.as_bytes().to_vec()),
        (
            "odd",
            "<S><a>1</a>\n   <b>Größe ☃ 日本</b><c   >x</c  >\n\n\n<d>\n  7\n</d></S>\n\n"
                .as_bytes()
                .to_vec(),
        ),
        ("single-leaf", b"<only>5</only>".to_vec()),
    ]
}

#[test]
fn parse_and_render_unchanged_is_the_same_bytes() {
    for (name, bytes) in fixtures() {
        let doc = Doc::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(doc.render(), bytes, "{name}");
        assert_eq!(doc.hash(), sha256(&bytes), "{name}");
    }
}

#[test]
fn types_come_from_the_value_alone() {
    let kinds = |s: &str| infer(s);
    assert_eq!(kinds("True"), Kind::Bool);
    assert_eq!(kinds("false"), Kind::Bool);
    assert_eq!(kinds("-12"), Kind::Int);
    assert_eq!(kinds("12"), Kind::Int);
    assert_eq!(kinds("1.250"), Kind::Float);
    assert_eq!(kinds("1e5"), Kind::Float);
    for text in [
        "", "-", "inf", "NaN", "infinity", "1.2.3", " 1", "1 ", "0x10", "Quiet", "+", ".",
    ] {
        assert_eq!(kinds(text), Kind::Text, "{text:?}");
    }
    assert_eq!(kinds(&"9".repeat(60)), Kind::Float);
}

#[test]
fn fields_are_read_as_groups_lists_and_dictionaries() {
    let doc = Doc::parse(&fixtures()[0].1).unwrap();
    let top = doc.top();
    assert_eq!(top.name, "ModSettings");
    let kind = |p: &str| doc.find(p).unwrap().kind;
    let base = "SettingsBlock/ModSettings";
    assert_eq!(kind(&format!("{base}/maxPawnsPerRaid")), Kind::Int);
    assert_eq!(kind(&format!("{base}/steelCostFactor")), Kind::Float);
    assert_eq!(kind(&format!("{base}/showLetters")), Kind::Bool);
    assert_eq!(kind(&format!("{base}/alertSound")), Kind::Text);
    assert_eq!(kind(&format!("{base}/disabledDefs")), Kind::List);
    assert_eq!(kind(&format!("{base}/limits")), Kind::Dict);
    assert_eq!(kind(&format!("{base}/perDef/li[1]")), Kind::Group);
    let note = doc.find(&format!("{base}/note")).unwrap();
    assert_eq!(note.value, "Fish & chips <3 >");
    let wrapped = doc.find(&format!("{base}/wrapped")).unwrap();
    assert_eq!(wrapped.value, "raw <b>text</b>");
    let steel = doc.find(&format!("{base}/limits/values/li[1]")).unwrap();
    assert_eq!(steel.key.as_deref(), Some("Steel"));
    assert_eq!(steel.kind, Kind::Float);
    let rows = doc.rows();
    assert_eq!(rows[0].label, "Max pawns per raid");
    assert_eq!(rows[0].raw, "maxPawnsPerRaid");
    assert!(rows.iter().any(|r| r.label == "Steel" && r.raw == "key"));
    assert!(rows.iter().any(|r| r.label == "Item 2" && r.heading));
}

#[test]
fn field_names_become_words() {
    for (raw, said) in [
        ("maxPawnsPerRaid", "Max pawns per raid"),
        ("steelCostFactor", "Steel cost factor"),
        ("showLetters", "Show letters"),
        ("HTTPServerPort", "HTTP server port"),
        ("some_snake_name", "Some snake name"),
        ("x2Speed", "X2 speed"),
        ("a", "A"),
        ("", ""),
    ] {
        assert_eq!(readable(raw), said, "{raw}");
    }
}

/// A new value of the same type as `n`'s.
fn other(n: &Node) -> String {
    match n.kind {
        Kind::Bool => {
            if n.value.eq_ignore_ascii_case("true") {
                "false".into()
            } else {
                "true".into()
            }
        }
        Kind::Int => "7".into(),
        Kind::Float => "3.75".into(),
        _ => "zz & <q> \"x\"".into(),
    }
}

fn editable(doc: &Doc) -> Vec<Node> {
    doc.leaves()
        .into_iter()
        .filter(|n| n.text.is_some() || n.empty_tag)
        .cloned()
        .collect()
}

#[test]
fn one_edit_changes_only_its_range() {
    for (name, bytes) in fixtures() {
        let doc = Doc::parse(&bytes).unwrap();
        for leaf in editable(&doc) {
            let new = other(&leaf);
            let out = doc.set(&leaf.path, &new).unwrap_or_else(|e| {
                panic!("{name} {}: {e}", leaf.path);
            });
            let range = leaf.text.clone().unwrap_or(leaf.range.clone());
            let tail = doc.text.len() - range.end;
            assert_eq!(
                out.text[..range.start],
                doc.text[..range.start],
                "{name} {}",
                leaf.path
            );
            assert_eq!(
                out.text[out.text.len() - tail..],
                doc.text[range.end..],
                "{name} {}",
                leaf.path
            );
            // The same tree, but for that one value.
            assert_eq!(out.bom, doc.bom);
            assert_eq!(out.changes_from(&doc), 1, "{name} {}", leaf.path);
            let got = &out.find(&leaf.path).unwrap().value;
            assert!(got.eq_ignore_ascii_case(&new), "{name} {}", leaf.path);
        }
    }
}

#[test]
fn every_leaf_set_and_set_back_is_the_same_bytes() {
    let mut walked = 0;
    for (name, bytes) in fixtures() {
        let doc = Doc::parse(&bytes).unwrap();
        for leaf in editable(&doc) {
            // `<x/>` comes back as `<x></x>`: the same meaning, not the same bytes.
            if leaf.empty_tag {
                continue;
            }
            let there = doc.set(&leaf.path, &other(&leaf)).unwrap();
            let back = there.set(&leaf.path, &leaf.value).unwrap();
            assert_eq!(back.render(), bytes, "{name} {}", leaf.path);
            walked += 1;
        }
    }
    assert!(walked > 25, "{walked}");
}

#[test]
fn setting_the_value_it_has_changes_nothing() {
    let doc = Doc::parse(&fixtures()[0].1).unwrap();
    for leaf in editable(&doc) {
        let same = doc.set(&leaf.path, &leaf.value).unwrap();
        assert_eq!(same.render(), doc.render(), "{}", leaf.path);
    }
}

#[test]
fn a_boolean_keeps_the_case_it_was_written_in() {
    let doc = Doc::parse(&fixtures()[1].1).unwrap();
    let on = doc
        .find("SettingsBlock/ModSettings/on")
        .unwrap()
        .path
        .clone();
    let out = doc.set(&on, "false").unwrap();
    assert!(out.text.contains("<on>FALSE</on>"));
    let doc = Doc::parse(&fixtures()[0].1).unwrap();
    let out = doc.set("SettingsBlock/ModSettings/quiet", "True").unwrap();
    assert!(out.text.contains("<quiet>true</quiet>"));
    let out = doc
        .set("SettingsBlock/ModSettings/showLetters", "FALSE")
        .unwrap();
    assert!(out.text.contains("<showLetters>False</showLetters>"));
}

#[test]
fn a_cdata_section_stays_one_and_an_empty_tag_gets_content() {
    let doc = Doc::parse(&fixtures()[0].1).unwrap();
    let out = doc
        .set("SettingsBlock/ModSettings/wrapped", "a & b")
        .unwrap();
    assert!(out.text.contains("<wrapped><![CDATA[a & b]]></wrapped>"));
    let out = doc
        .set("SettingsBlock/ModSettings/empty", "hi & bye")
        .unwrap();
    assert!(out.text.contains("\t\t<empty>hi &amp; bye</empty>\n"));
    assert_eq!(
        doc.find("SettingsBlock/ModSettings/empty").unwrap().value,
        ""
    );
    let out = doc.set("SettingsBlock/ModSettings/blank", "x").unwrap();
    assert!(out.text.contains("<blank>x</blank>"));
    // Attributes on a self-closing leaf stay.
    let doc = Doc::parse(&fixtures()[2].1).unwrap();
    let out = doc.set("SettingsBlock/ModSettings/c", "9").unwrap();
    assert!(out.text.contains("<c d=\"1\">9</c>"));
}

#[test]
fn a_value_that_doesnt_fit_its_type_is_refused_never_coerced() {
    let doc = Doc::parse(&fixtures()[0].1).unwrap();
    let base = "SettingsBlock/ModSettings/";
    for (field, bad) in [
        ("maxPawnsPerRaid", "twelve"),
        ("maxPawnsPerRaid", "1.5"),
        ("maxPawnsPerRaid", ""),
        ("steelCostFactor", "NaN"),
        ("steelCostFactor", "1,5"),
        ("showLetters", "yes"),
        ("showLetters", "1"),
        ("alertSound", "bad \u{1}"),
        ("alertSound", "a\rb"),
    ] {
        let why = doc.set(&format!("{base}{field}"), bad);
        assert!(why.is_err(), "{field} = {bad:?}");
    }
    // A float field takes a whole number as typed.
    let out = doc.set(&format!("{base}steelCostFactor"), "2").unwrap();
    assert!(out.text.contains("<steelCostFactor>2</steelCostFactor>"));
    // A list isn't a value, and a path that isn't there isn't one either.
    assert!(doc.set(&format!("{base}disabledDefs"), "x").is_err());
    assert!(doc.set("Nope/here", "x").is_err());
    // A leaf with a comment inside can be read and not changed.
    let commented = Doc::parse(b"<S><a>1<!-- x -->2</a></S>").unwrap();
    assert!(commented.set("S/a", "5").is_err());
}

#[test]
fn text_that_isnt_utf8_or_xml_is_refused() {
    assert!(Doc::parse(b"<a>\xff</a>").is_err());
    assert!(Doc::parse(b"<a>1</b>").is_err());
    assert!(Doc::parse(b"").is_err());
    assert!(Doc::parse(b"<?xml version=\"1.0\" encoding=\"utf-16\"?><a>1</a>").is_err());
    assert!(Doc::parse(b"<?xml version='1.0' encoding='UTF-8'?><a>1</a>").is_ok());
}

#[test]
fn dictionary_and_list_entries_are_edited_by_path() {
    let doc = Doc::parse(&fixtures()[0].1).unwrap();
    let out = doc
        .set("SettingsBlock/ModSettings/limits/values/li[0]", "11")
        .unwrap();
    assert!(
        out.text
            .contains("<values><li>11</li><li>2.5</li></values>")
    );
    let out = doc
        .set("SettingsBlock/ModSettings/disabledDefs/li[1]", "Bow")
        .unwrap();
    assert!(
        out.text
            .contains("<!-- inside the list -->\n\t\t\t<li>Bow</li>")
    );
    let out = doc
        .set("SettingsBlock/ModSettings/perDef/li[1]/allowed", "True")
        .unwrap();
    assert_eq!(out.changes_from(&doc), 1);
}

const LISTED: &str = "<S>\r\n\t<tags>\r\n\t\t<li>a</li>\r\n\t\t<!-- kept -->\r\n\t\t<li>b</li>\r\n\t</tags>\r\n\t<one>\r\n\t\t<li>x</li>\r\n\t</one>\r\n</S>";

#[test]
fn list_items_are_added_after_the_last_and_removed_with_their_line() {
    let doc = Doc::parse(LISTED.as_bytes()).unwrap();
    let added = doc.add_item("S/tags").unwrap();
    let text = String::from_utf8(added.render()).unwrap();
    assert!(
        text.contains("<li>b</li>\r\n\t\t<li>b</li>\r\n\t</tags>"),
        "{text:?}"
    );
    assert_eq!(added.find("S/tags").unwrap().children.len(), 3);
    // The comment and the rest of the file are as they were.
    assert!(text.contains("<!-- kept -->") && text.contains("<one>"));
    assert_eq!(added.changes_from(&doc), 1);

    let removed = doc.remove_item("S/tags/li[0]").unwrap();
    let text = String::from_utf8(removed.render()).unwrap();
    assert!(text.contains("<tags>\r\n\t\t<!-- kept -->\r\n\t\t<li>b</li>\r\n\t</tags>"));
    assert_eq!(removed.find("S/tags/li[0]").unwrap().value, "b");
    // Taking out the last item leaves no leaf behind, and still counts as a change.
    let last = doc.remove_item("S/tags/li[1]").unwrap();
    assert_eq!(last.changes_from(&doc), 1);
}

#[test]
fn list_edits_refuse_what_is_not_a_list_or_would_empty_one() {
    let doc = Doc::parse(LISTED.as_bytes()).unwrap();
    assert!(doc.add_item("S/missing").is_err());
    assert!(doc.add_item("S/tags/li[0]").is_err());
    assert!(doc.remove_item("S/tags").is_err());
    assert!(doc.remove_item("S/one/li[0]").is_err());
    assert!(doc.remove_item("S/tags/li[7]").is_err());
}

#[test]
fn a_list_edit_counts_once_and_is_never_lost_when_only_markup_differs() {
    let three = "<S>\n\t<tags>\n\t\t<li>a</li>\n\t\t<li>b</li>\n\t\t<li>c</li>\n\t</tags>\n</S>";
    let doc = Doc::parse(three.as_bytes()).unwrap();
    // The first of three out moves the others, but it is one change.
    let less = doc.remove_item("S/tags/li[0]").unwrap();
    assert_eq!(less.changes_from(&doc), 1);
    assert_eq!(less.reshaped(&doc), vec![("S/tags".to_owned(), true)]);
    // A whole item in is one change too, not a change for each leaf in it.
    let rich = "<S>\n\t<a>1</a>\n\t<perDef>\n\t\t<li>\n\t\t\t<n>x</n>\n\t\t\t<on>True</on>\n\t\t</li>\n\t</perDef>\n</S>";
    let rich = Doc::parse(rich.as_bytes()).unwrap();
    let more = rich.add_item("S/perDef").unwrap();
    assert_eq!(more.changes_from(&rich), 1);
    assert_eq!(more.reshaped(&rich), vec![("S/perDef".to_owned(), false)]);
    // Edits elsewhere still count beside it.
    assert_eq!(more.set("S/a", "2").unwrap().changes_from(&rich), 2);

    // Items that differ only in an attribute: no value changes, the text does.
    let attrs = "<S>\n\t<l>\n\t\t<li Class=\"A\">x</li>\n\t\t<li Class=\"B\">x</li>\n\t</l>\n</S>";
    let doc = Doc::parse(attrs.as_bytes()).unwrap();
    let swapped = doc
        .remove_item("S/l/li[0]")
        .unwrap()
        .add_item("S/l")
        .unwrap();
    assert_ne!(swapped.render(), doc.render());
    assert!(swapped.changes_from(&doc) >= 1);
}

#[test]
fn only_a_list_with_another_item_can_lose_one() {
    let doc = Doc::parse(LISTED.as_bytes()).unwrap();
    let rows = doc.rows();
    let of = |path: &str| rows.iter().find(|r| r.path == path).unwrap().removable;
    assert!(of("S/tags/li[0]") && of("S/tags/li[1]"));
    assert!(!of("S/one/li[0]"));
    assert!(!of("S/tags"));
}

#[test]
fn a_new_item_goes_after_a_comment_trailing_the_last_one() {
    let text = "<S>\n\t<l>\n\t\t<li>a</li>\n\t\t<li>b</li> <!-- note -->\n\t</l>\n</S>";
    let doc = Doc::parse(text.as_bytes()).unwrap();
    let out = String::from_utf8(doc.add_item("S/l").unwrap().render()).unwrap();
    assert!(
        out.contains("<li>b</li> <!-- note -->\n\t\t<li>b</li>\n\t</l>"),
        "{out:?}"
    );
    // Taking the item out leaves its comment where it was.
    let out = String::from_utf8(doc.remove_item("S/l/li[1]").unwrap().render()).unwrap();
    assert!(out.contains("<li>a</li> <!-- note -->"), "{out:?}");
}

#[test]
fn insert_child_adds_one_line_in_the_files_own_form_and_nothing_else() {
    let base = "SettingsBlock/ModSettings";
    for (name, bytes) in fixtures() {
        let Ok(doc) = Doc::parse(&bytes) else {
            continue;
        };
        if doc.find(base).is_none() {
            continue;
        }
        let out = doc
            .insert_child(base, "newKey", "a < b")
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let (a, b) = (
            String::from_utf8(doc.render()).unwrap(),
            String::from_utf8(out.render()).unwrap(),
        );
        // Taking the new line out gives the original back, byte for byte.
        let eol = if a.contains("\r\n") { "\r\n" } else { "\n" };
        let line = b
            .lines()
            .find(|l| l.contains("<newKey>"))
            .unwrap_or_else(|| panic!("{name}: no new line"));
        assert!(
            line.trim_start().starts_with("<newKey>a &lt; b</newKey>"),
            "{name}"
        );
        assert_eq!(b.replacen(&format!("{eol}{line}"), "", 1), a, "{name}");
        assert_eq!(
            out.find(&format!("{base}/newKey")).unwrap().value,
            "a < b",
            "{name}"
        );
        // Twice, and a bad name, are refused.
        assert!(out.insert_child(base, "newKey", "x").is_err(), "{name}");
        assert!(doc.insert_child(base, "a b", "x").is_err(), "{name}");
    }
}
