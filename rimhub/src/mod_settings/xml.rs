//! The XML model of a mod settings file, for the editor: a view tree over roxmltree whose every
//! node knows its byte range in the original text. **An edit is a byte-range replacement in that
//! text**, so everything outside the range (comments, unknown elements, attributes, whitespace,
//! `\r\n`, the byte-order mark, the declaration) stays as it was by construction.
//!
//! Types are a guess from the value alone (the game writes none): `True`/`False`, whole numbers,
//! decimals; anything else is text. A value that doesn't parse as its field's type is refused,
//! never coerced. After every edit the whole file is parsed again, and an edit that leaves it
//! unparsable, or reads back as something else, is refused.
//!
//! No I/O here: callers read and write bytes.

use std::collections::HashMap;
use std::ops::Range;

use super::write::sha256;
use crate::language::tr;
use crate::tr;

const BOM: &[u8] = b"\xEF\xBB\xBF";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bool,
    Int,
    Float,
    Text,
    /// Elements with names of their own.
    Group,
    /// Every child is an `<li>`.
    List,
    /// `<keys>` and `<values>`, each a list, as many of one as the other.
    Dict,
}

impl Kind {
    pub fn is_leaf(self) -> bool {
        matches!(self, Kind::Bool | Kind::Int | Kind::Float | Kind::Text)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    /// The element's name (`li` for a list entry).
    pub name: String,
    /// A dictionary entry's key.
    pub key: Option<String>,
    /// `Root/child/list/li[2]`: stable across edits of values.
    pub path: String,
    pub kind: Kind,
    /// A leaf's text, entities decoded.
    pub value: String,
    /// The whole element.
    pub range: Range<usize>,
    /// Where a leaf's content is, for a leaf that can be changed (only text inside it).
    pub text: Option<Range<usize>>,
    /// `<x/>`: the element is replaced, not its content.
    pub empty_tag: bool,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Doc {
    bom: bool,
    text: String,
    hash: String,
    root: Node,
}

/// What `kind` a value reads as.
pub fn infer(value: &str) -> Kind {
    if value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false") {
        return Kind::Bool;
    }
    let digits = value.strip_prefix('-').unwrap_or(value);
    if !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && value.parse::<i128>().is_ok()
    {
        return Kind::Int;
    }
    if is_float(value) {
        return Kind::Float;
    }
    Kind::Text
}

fn is_float(value: &str) -> bool {
    // Rust's parser also takes `inf` and `NaN`, which are words here.
    value.bytes().any(|b| b.is_ascii_digit())
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'))
        && value.parse::<f64>().is_ok_and(f64::is_finite)
}

/// "maxPawnsPerRaid" as "Max pawns per raid": words split at lower-to-upper changes and
/// underscores, acronyms kept.
pub fn readable(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if c == '_' || c == '-' || c == ' ' || c == '.' {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            continue;
        }
        let prev = i.checked_sub(1).map(|p| chars[p]);
        let next = chars.get(i + 1).copied();
        let boundary = c.is_uppercase()
            && prev.is_some_and(|p| {
                p.is_lowercase()
                    || p.is_ascii_digit()
                    || (p.is_uppercase() && next.is_some_and(char::is_lowercase))
            });
        if boundary && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        word.push(c);
    }
    if !word.is_empty() {
        words.push(word);
    }
    let mut out = String::new();
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let acronym =
            w.chars().count() > 1 && w.chars().all(|c| c.is_uppercase() || c.is_ascii_digit());
        if acronym {
            out.push_str(w);
        } else if i == 0 {
            let mut cs = w.chars();
            if let Some(first) = cs.next() {
                out.extend(first.to_uppercase());
                out.push_str(&cs.as_str().to_lowercase());
            }
        } else {
            out.push_str(&w.to_lowercase());
        }
    }
    if out.is_empty() { name.to_owned() } else { out }
}

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

/// A character XML 1.0 allows, other than a carriage return (which a parser turns into a line
/// feed, so it wouldn't read back).
fn valid_char(c: char) -> bool {
    matches!(c, '\t' | '\n') || (c >= ' ' && c != '\u{fffe}' && c != '\u{ffff}')
}

/// The sentence for a value that doesn't fit `kind`; `None` when it does.
pub fn refuse(kind: Kind, value: &str) -> Option<String> {
    match kind {
        Kind::Bool if infer(value) != Kind::Bool => Some(tr("Not True or False").into()),
        Kind::Int if infer(value) != Kind::Int => Some(tr("Not a whole number").into()),
        Kind::Float if !is_float(value) && infer(value) != Kind::Int => {
            Some(tr("Not a number").into())
        }
        Kind::Group | Kind::List | Kind::Dict => Some(tr("This isn't a single value").into()),
        _ if !value.chars().all(valid_char) => {
            Some(tr("That text has a character an XML file can't hold").into())
        }
        _ => None,
    }
}

impl Doc {
    /// Reads `bytes` as UTF-8 XML, with or without a byte-order mark.
    pub fn parse(bytes: &[u8]) -> Result<Doc, String> {
        let (bom, body) = match bytes.strip_prefix(BOM) {
            Some(rest) => (true, rest),
            None => (false, bytes),
        };
        let text = std::str::from_utf8(body)
            .map_err(|_| tr("The file isn't UTF-8 text"))?
            .to_owned();
        Doc::build(bom, text, sha256(bytes))
    }

    fn build(bom: bool, text: String, hash: String) -> Result<Doc, String> {
        if let Some(declared) = declared_encoding(&text)
            && !declared.eq_ignore_ascii_case("utf-8")
            && !declared.eq_ignore_ascii_case("utf8")
        {
            return Err(tr!("The file says it is {}, not UTF-8", declared));
        }
        let parsed = roxmltree::Document::parse(&text)
            .map_err(|e| tr!("The file isn't valid XML: {}", e))?;
        let root = node(parsed.root_element(), String::new(), None, &text);
        Ok(Doc {
            bom,
            text,
            hash,
            root,
        })
    }

    /// The `Class` the file's settings block names (`<ModSettings Class="Ns.Type">`), if any.
    pub fn class(&self) -> Option<String> {
        let parsed = roxmltree::Document::parse(&self.text).ok()?;
        parsed
            .descendants()
            .filter(|n| n.is_element())
            .find_map(|n| n.attribute("Class"))
            .map(str::to_owned)
    }

    /// The SHA-256 of the bytes this was read from: what a save expects to find on disk.
    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// The file as it goes to disk.
    pub fn render(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.text.len() + 3);
        if self.bom {
            out.extend_from_slice(BOM);
        }
        out.extend_from_slice(self.text.as_bytes());
        out
    }

    /// The settings themselves: below the wrappers (`SettingsBlock/ModSettings`) that hold
    /// nothing else.
    pub fn top(&self) -> &Node {
        let mut at = &self.root;
        // A lone list stays a row of its own, so its Add button has somewhere to be.
        while at.kind == Kind::Group
            && at.children.len() == 1
            && !at.children[0].kind.is_leaf()
            && at.children[0].kind != Kind::List
        {
            at = &at.children[0];
        }
        at
    }

    pub fn find(&self, path: &str) -> Option<&Node> {
        fn go<'a>(n: &'a Node, path: &str) -> Option<&'a Node> {
            if n.path == path {
                return Some(n);
            }
            // Only the branch whose path leads there.
            n.children
                .iter()
                .filter(|c| {
                    path.strip_prefix(c.path.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                })
                .find_map(|c| go(c, path))
        }
        go(&self.root, path)
    }

    /// Every leaf, by path.
    pub fn leaves(&self) -> Vec<&Node> {
        fn go<'a>(n: &'a Node, out: &mut Vec<&'a Node>) {
            if n.kind.is_leaf() {
                out.push(n);
            }
            n.children.iter().for_each(|c| go(c, out));
        }
        let mut out = Vec::new();
        go(&self.root, &mut out);
        out
    }

    /// The lists whose number of items differs from `other`'s, outermost first, each with whether
    /// it has fewer now. Their items' paths no longer say which item is which, so a list that
    /// changed length counts as one change and shows no per-item marks.
    pub fn reshaped(&self, other: &Doc) -> Vec<(String, bool)> {
        fn go(n: &Node, other: &Doc, out: &mut Vec<(String, bool)>) {
            if n.kind == Kind::List
                && let Some(was) = other.find(&n.path).filter(|o| o.kind == Kind::List)
                && was.children.len() != n.children.len()
            {
                out.push((n.path.clone(), n.children.len() < was.children.len()));
                return;
            }
            n.children.iter().for_each(|c| go(c, other, out));
        }
        let mut out = Vec::new();
        go(&self.root, other, &mut out);
        out
    }

    /// How many changes there are from `other`: leaves holding something else, and each list that
    /// has more or fewer items. Never 0 for a document that renders differently.
    pub fn changes_from(&self, other: &Doc) -> usize {
        let before: HashMap<&str, &str> = other
            .leaves()
            .into_iter()
            .map(|n| (n.path.as_str(), n.value.as_str()))
            .collect();
        let lists = self.reshaped(other);
        let inside = |path: &str| {
            lists.iter().find(|(l, _)| {
                path.strip_prefix(l.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
            })
        };
        let leaves = self
            .leaves()
            .into_iter()
            .filter(|n| match inside(&n.path) {
                // Items after a removed one moved: their paths mean other items now.
                Some((_, true)) => false,
                // New items are the list's one change; the old ones are compared as before.
                Some((_, false)) => {
                    before.contains_key(n.path.as_str())
                        && before.get(n.path.as_str()) != Some(&n.value.as_str())
                }
                None => before.get(n.path.as_str()) != Some(&n.value.as_str()),
            })
            .count();
        let n = leaves + lists.len();
        if n == 0 && self.render() != other.render() {
            1
        } else {
            n
        }
    }

    /// A copy of the list's last item put after it, with the same indentation: the new item is
    /// then edited like any other. A list is never left empty (an empty list isn't a list in the
    /// file any more, and the editor couldn't tell it was one).
    pub fn add_item(&self, list: &str) -> Result<Doc, String> {
        let at = self
            .find(list)
            .filter(|n| n.kind == Kind::List)
            .ok_or_else(|| tr!("No list is at {}", list))?;
        let last = at.children.last().ok_or_else(|| tr("This list is empty"))?;
        let copy = self.text[last.range.clone()].to_owned();
        let sep = self.gap_before(last.range.start).to_owned();
        // After a comment that follows the item on its line, so the comment stays with its item.
        let line = self.text[last.range.end..]
            .split('\n')
            .next()
            .unwrap_or_default()
            .trim_end();
        let after = match line.trim_start() {
            c if c.starts_with("<!--") && c.ends_with("-->") && c.matches("<!--").count() == 1 => {
                line.len()
            }
            _ => 0,
        };
        let mut text = self.text.clone();
        text.insert_str(last.range.end + after, &format!("{sep}{copy}"));
        self.checked(text, list, at.children.len() + 1)
    }

    /// The item at `item` (an `li` of a list) taken out, with the line it sat on. A comment that
    /// follows it on the same line stays behind.
    pub fn remove_item(&self, item: &str) -> Result<Doc, String> {
        let (list, _) = item
            .rsplit_once('/')
            .ok_or_else(|| tr!("No list item is at {}", item))?;
        let parent = self
            .find(list)
            .filter(|n| n.kind == Kind::List)
            .ok_or_else(|| tr!("No list item is at {}", item))?;
        let at = parent
            .children
            .iter()
            .find(|c| c.path == item)
            .ok_or_else(|| tr!("No list item is at {}", item))?;
        if parent.children.len() < 2 {
            return Err(tr("A list keeps at least one item here").into());
        }
        let start = at.range.start - self.gap_before(at.range.start).len();
        let mut text = self.text.clone();
        text.replace_range(start..at.range.end, "");
        self.checked(text, list, parent.children.len() - 1)
    }

    /// A new `<name>value</name>` as the last child of the settings block at `parent`, on a line
    /// of its own in the file's form: the indent of the block's other settings (one tab deeper
    /// than the block when it has none) and the file's line ending. The game's `Scribe` leaves
    /// out every setting that is at its default, so a file often lacks the one to be set.
    /// Nothing else changes by a byte.
    pub fn insert_child(&self, parent: &str, name: &str, value: &str) -> Result<Doc, String> {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(tr!("{} isn't a setting's name", format!("{name:?}")));
        }
        let at = self
            .find(parent)
            // A block with settings, or one with nothing in it (`<x/>` or only whitespace).
            .filter(|n| {
                n.kind == Kind::Group
                    || n.empty_tag
                    || (n.children.is_empty() && n.value.trim().is_empty())
            })
            .ok_or_else(|| tr!("No settings block is at {}", parent))?;
        if at.children.iter().any(|c| c.name == name) {
            return Err(tr!("{} is there already", name));
        }
        let eol = if self.text.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        // The whitespace that starts the line `pos` is on, if nothing else does.
        let indent_at = |pos: usize| -> Option<&str> {
            let line = &self.text[..pos];
            let start = line.rfind('\n').map_or(0, |n| n + 1);
            let gap = &line[start..];
            gap.chars().all(|c| c == ' ' || c == '\t').then_some(gap)
        };
        let outer = indent_at(at.range.start).unwrap_or_default();
        let inner = at
            .children
            .first()
            .and_then(|c| indent_at(c.range.start))
            .map_or_else(|| format!("{outer}\t"), str::to_owned);
        let new = format!("{eol}{inner}<{name}>{}</{name}>", escape(value));
        let slice = &self.text[at.range.clone()];
        let mut text = self.text.clone();
        if at.empty_tag {
            // `<ModSettings Class="x"/>` becomes a block with the one setting in it.
            let open = slice[..slice.len() - 2].trim_end();
            let tag = at.name.as_str();
            text.replace_range(
                at.range.clone(),
                &format!("{open}>{new}{eol}{outer}</{tag}>"),
            );
        } else {
            let close = at.range.start
                + slice
                    .rfind("</")
                    .ok_or_else(|| tr("That block has no end"))?;
            // After the last thing in the block, before the whitespace that leads to its end tag.
            let end = close - self.gap_before(close).len();
            text.insert_str(end, &new);
        }
        let mut out = Doc::build(self.bom, text, String::new())
            .map_err(|_| tr("That change would leave the file unreadable, so it was refused"))?;
        out.hash = self.hash.clone();
        match out.find(&join(parent, name)) {
            Some(n) if n.value == value => Ok(out),
            _ => Err(tr("That value wouldn't read back as typed, so it was refused").into()),
        }
    }

    /// The whitespace just before `at`.
    fn gap_before(&self, at: usize) -> &str {
        let before = &self.text[..at];
        &before[before.trim_end_matches(char::is_whitespace).len()..]
    }

    /// `text` as a document, if it still reads and the list at `list` has `items`.
    fn checked(&self, text: String, list: &str, items: usize) -> Result<Doc, String> {
        let mut out = Doc::build(self.bom, text, String::new())
            .map_err(|_| tr("That change would leave the file unreadable, so it was refused"))?;
        out.hash = self.hash.clone();
        match out.find(list) {
            Some(n) if n.kind == Kind::List && n.children.len() == items => Ok(out),
            _ => Err(tr("That change wouldn't read back as asked, so it was refused").into()),
        }
    }

    /// `value` as the leaf at `path`'s new text, and nothing else changed.
    pub fn set(&self, path: &str, value: &str) -> Result<Doc, String> {
        let at = self
            .find(path)
            .ok_or_else(|| tr!("No setting is at {}", path))?;
        if !at.kind.is_leaf() {
            return Err(tr("This isn't a single value").into());
        }
        let Some(content) = at
            .text
            .clone()
            .or_else(|| at.empty_tag.then(|| at.range.clone()))
        else {
            return Err(tr("This setting has a comment inside it, so it can only be read").into());
        };
        if let Some(why) = refuse(at.kind, value) {
            return Err(why);
        }
        // What the file will say: a boolean keeps the case it was written in.
        let value = match at.kind {
            Kind::Bool => bool_like(&at.value, value),
            _ => value.to_owned(),
        };
        if value == at.value {
            return Ok(self.clone());
        }
        let old = &self.text[content.clone()];
        let new = if at.empty_tag {
            let open = old[..old.len() - 2].trim_end();
            format!("{open}>{}</{}>", escape(&value), at.name)
        } else if let Some(inner) = old
            .strip_prefix("<![CDATA[")
            .and_then(|o| o.strip_suffix("]]>"))
            && !inner.contains("]]>")
            && !value.contains("]]>")
        {
            // Text that was a CDATA section stays one.
            format!("<![CDATA[{value}]]>")
        } else {
            escape(&value)
        };
        let mut text = String::with_capacity(self.text.len() + new.len());
        text.push_str(&self.text[..content.start]);
        text.push_str(&new);
        text.push_str(&self.text[content.end..]);
        let mut out = Doc::build(self.bom, text, String::new())
            .map_err(|_| tr("That change would leave the file unreadable, so it was refused"))?;
        out.hash = self.hash.clone();
        match out.find(path) {
            Some(n) if n.value == value => Ok(out),
            _ => Err(tr("That value wouldn't read back as typed, so it was refused").into()),
        }
    }
}

/// `new` (some spelling of true or false) in the style `old` was written in.
fn bool_like(old: &str, new: &str) -> String {
    let truth = new.eq_ignore_ascii_case("true");
    let word = if truth { "true" } else { "false" };
    if old.chars().all(|c| c.is_lowercase()) {
        word.to_owned()
    } else if old.chars().all(|c| c.is_uppercase()) {
        word.to_uppercase()
    } else {
        let mut cs = word.chars();
        cs.next()
            .map(|f| f.to_uppercase().chain(cs).collect())
            .unwrap_or_default()
    }
}

/// `encoding="…"` in the XML declaration.
fn declared_encoding(text: &str) -> Option<&str> {
    let head = text.trim_start().strip_prefix("<?xml")?;
    let decl = &head[..head.find("?>")?];
    let at = decl.find("encoding")?;
    let rest = decl[at + 8..].trim_start().strip_prefix('=')?.trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let rest = &rest[1..];
    Some(&rest[..rest.find(quote)?])
}

fn segment(name: &str, at: usize, same: usize) -> String {
    if same > 1 {
        format!("{name}[{at}]")
    } else {
        name.to_owned()
    }
}

fn join(parent: &str, segment: &str) -> String {
    if parent.is_empty() {
        segment.to_owned()
    } else {
        format!("{parent}/{segment}")
    }
}

fn node(n: roxmltree::Node, path: String, key: Option<String>, src: &str) -> Node {
    let name = n.tag_name().name().to_owned();
    let path = if path.is_empty() { name.clone() } else { path };
    let range = n.range();
    let elems: Vec<roxmltree::Node> = n.children().filter(roxmltree::Node::is_element).collect();
    let base = Node {
        name,
        key,
        path: path.clone(),
        kind: Kind::Group,
        value: String::new(),
        range: range.clone(),
        text: None,
        empty_tag: false,
        children: Vec::new(),
    };
    if elems.is_empty() {
        return leaf(n, base, src);
    }
    let all_li = elems.iter().all(|e| e.tag_name().name() == "li");
    if all_li {
        let children = elems
            .iter()
            .enumerate()
            .map(|(i, e)| node(*e, join(&path, &format!("li[{i}]")), None, src))
            .collect();
        return Node {
            kind: Kind::List,
            children,
            ..base
        };
    }
    if let [keys, values] = elems.as_slice()
        && keys.tag_name().name() == "keys"
        && values.tag_name().name() == "values"
    {
        let ks: Vec<_> = keys
            .children()
            .filter(roxmltree::Node::is_element)
            .collect();
        let vs: Vec<_> = values
            .children()
            .filter(roxmltree::Node::is_element)
            .collect();
        let li = |l: &[roxmltree::Node]| l.iter().all(|e| e.tag_name().name() == "li");
        if ks.len() == vs.len() && li(&ks) && li(&vs) {
            let children = ks
                .iter()
                .zip(&vs)
                .enumerate()
                .map(|(i, (k, v))| {
                    let key: String = k.children().filter_map(|c| c.text()).collect();
                    node(*v, join(&path, &format!("values/li[{i}]")), Some(key), src)
                })
                .collect();
            return Node {
                kind: Kind::Dict,
                children,
                ..base
            };
        }
    }
    let children = elems
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let name = e.tag_name().name();
            let same = elems.iter().filter(|o| o.tag_name().name() == name).count();
            let nth = elems[..i]
                .iter()
                .filter(|o| o.tag_name().name() == name)
                .count();
            node(*e, join(&path, &segment(name, nth, same)), None, src)
        })
        .collect();
    Node { children, ..base }
}

fn leaf(n: roxmltree::Node, base: Node, src: &str) -> Node {
    let range = n.range();
    let kids: Vec<roxmltree::Node> = n.children().collect();
    let value: String = kids.iter().filter_map(|c| c.text()).collect();
    let only_text = kids.iter().all(roxmltree::Node::is_text);
    let slice = &src[range.clone()];
    let (text, empty_tag) = match (kids.first(), kids.last()) {
        (Some(first), Some(last)) if only_text => {
            (Some(first.range().start..last.range().end), false)
        }
        (Some(_), _) => (None, false),
        _ if slice.ends_with("/>") => (None, true),
        // `<x></x>`: the content is the empty place before the end tag.
        _ => match slice.rfind("</") {
            Some(at) => (Some(range.start + at..range.start + at), false),
            None => (None, false),
        },
    };
    let kind = if only_text { infer(&value) } else { Kind::Text };
    Node {
        kind,
        value,
        text,
        empty_tag,
        ..base
    }
}

/// One line of the editor: what to show for a node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub depth: usize,
    pub path: String,
    pub kind: Kind,
    /// What the row is called: the field's name made readable, "Item 3", or a dictionary key.
    pub label: String,
    /// The name as the file has it.
    pub raw: String,
    pub value: String,
    pub editable: bool,
    /// A group, list or dictionary's own line; its entries follow it.
    pub heading: bool,
    pub count: usize,
    /// The row is an entry of a list with another besides it, so it can be taken out.
    pub removable: bool,
}

impl Doc {
    /// The rows of the editor, in file order.
    pub fn rows(&self) -> Vec<Row> {
        fn go(
            n: &Node,
            depth: usize,
            label: String,
            raw: String,
            siblings: usize,
            out: &mut Vec<Row>,
        ) {
            let heading = !n.kind.is_leaf();
            out.push(Row {
                depth,
                path: n.path.clone(),
                kind: n.kind,
                label,
                raw,
                value: n.value.clone(),
                editable: n.text.is_some() || n.empty_tag,
                heading,
                count: n.children.len(),
                removable: siblings > 1,
            });
            for (i, c) in n.children.iter().enumerate() {
                let (label, raw) = match (&n.kind, &c.key) {
                    (Kind::List, _) => (tr!("Item {}", i + 1), "li".to_owned()),
                    (_, Some(key)) => (key.clone(), "key".to_owned()),
                    _ => (readable(&c.name), c.name.clone()),
                };
                go(
                    c,
                    depth + 1,
                    label,
                    raw,
                    if n.kind == Kind::List {
                        n.children.len()
                    } else {
                        0
                    },
                    out,
                );
            }
        }
        let top = self.top();
        let mut out = Vec::new();
        if top.kind.is_leaf() {
            go(top, 0, readable(&top.name), top.name.clone(), 0, &mut out);
        } else {
            for (i, c) in top.children.iter().enumerate() {
                let (label, raw) = match (&top.kind, &c.key) {
                    (Kind::List, _) => (tr!("Item {}", i + 1), "li".to_owned()),
                    (_, Some(key)) => (key.clone(), "key".to_owned()),
                    _ => (readable(&c.name), c.name.clone()),
                };
                go(
                    c,
                    0,
                    label,
                    raw,
                    if top.kind == Kind::List {
                        top.children.len()
                    } else {
                        0
                    },
                    &mut out,
                );
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
