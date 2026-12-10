//! Types and defaults of a mod's settings, read from the mod's .NET DLL. Read-only.
//!
//! A mod's `ModSettings` subclass saves each setting in `ExposeData()` with
//! `Scribe_Values.Look(ref field, "key", default)`. The settings XML only holds the values that
//! differ from those defaults, so the defaults have to come from the code. This reads the DLL's
//! ECMA-335 metadata (PE file → CLI header → metadata streams → tables), finds the settings
//! class, takes each field's type from its signature, and walks `ExposeData`'s IL to pair each
//! `Look` call's field, key and default constant. Field initializers in the constructors fill in
//! when `Look` passes no default (or the type's zero value), since that's what a fresh file gets.
//!
//! The bytes are untrusted: every read is bounds-checked, sizes are capped, and anything not
//! understood leaves that field's default as `None` rather than failing the whole class.

// Only the tests call it until the settings editor shows defaults (a later package).
#![cfg_attr(not(test), allow(dead_code))]

use std::collections::HashMap;

/// DLLs bigger than this aren't read: no mod's settings assembly comes near it.
const MAX_DLL: usize = 64 << 20;
/// Method bodies bigger than this are skipped.
const MAX_BODY: usize = 1 << 20;
/// How far up a class's own bases (in the same DLL) to look, and how deep to follow
/// `base.ExposeData()`-style calls.
const MAX_DEPTH: usize = 8;

/// A setting's type, from the C# field's signature.
#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Bool,
    /// Every integer type, signed or not.
    Int,
    Float,
    Double,
    String,
    /// An enum defined in the same DLL, by its full name.
    Enum(String),
    /// `List<T>`.
    List(Box<Ty>),
    /// Anything else, by a readable name (`Verse.IntVec3`, `Dictionary<String, Int>`, `Int[]`).
    Other(String),
}

/// A setting's default value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    /// An enum member, by name.
    Enum(String),
    Null,
}

/// One setting saved by the class's `ExposeData`.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// The Scribe key: the element name in the settings XML.
    pub name: String,
    /// The C# field's name.
    pub field: String,
    pub ty: Ty,
    pub default: Option<Value>,
}

/// The settings saved by `class` (the settings XML's `Class="Namespace.Type"`, with `+` for a
/// nested type), in the order `ExposeData` saves them.
pub fn defaults(dll_bytes: &[u8], class: &str) -> Result<Vec<Field>, String> {
    if dll_bytes.len() > MAX_DLL {
        return Err("The mod's DLL is too big to read.".into());
    }
    let md =
        Metadata::parse(dll_bytes).ok_or("This file isn't a .NET assembly RimHub can read.")?;
    let ty = md
        .find_type(class)
        .ok_or_else(|| format!("The mod's DLL has no class {class}."))?;

    // The class and its bases in this DLL, base first: a base's settings and initializers come
    // first, and a derived class's override them.
    let mut chain = vec![ty];
    while chain.len() < MAX_DEPTH {
        match md.base_of(*chain.last().unwrap_or(&ty)) {
            Some(b) if !chain.contains(&b) => chain.push(b),
            _ => break,
        }
    }
    chain.reverse();

    let mut inits: HashMap<String, Raw> = HashMap::new();
    for &t in &chain {
        for m in md.methods_of(t) {
            if md.method_name(m).as_deref() == Some(".ctor") {
                let mut w = Walk::new(&md);
                w.method(m, 0);
                inits.extend(w.inits);
            }
        }
    }

    let mut w = Walk::new(&md);
    let mut seen = Vec::new();
    for &t in &chain {
        for m in md.methods_of(t) {
            if md.method_name(m).as_deref() == Some("ExposeData") && !seen.contains(&m) {
                seen.push(m);
                w.visited.extend(seen.iter().copied());
                w.method(m, 0);
            }
        }
    }

    let mut out: Vec<Field> = Vec::new();
    for look in w.looks {
        let ty = look
            .sig
            .as_deref()
            .and_then(|s| md.field_type(s))
            .unwrap_or_else(|| {
                if look.collection {
                    Ty::List(Box::new(Ty::Other("?".into())))
                } else {
                    Ty::Other("?".into())
                }
            });
        let given = look.default.as_ref().and_then(|r| md.value(r, &ty));
        let init = inits.get(&look.field).and_then(|r| md.value(r, &ty));
        let default = match given {
            Some(v) if !is_zero(&v) => Some(v),
            given => init.or(given),
        };
        let field = Field {
            name: look.key,
            field: look.field,
            ty,
            default,
        };
        // A key saved twice (a base and an override) keeps the later one, in the first's place.
        match out.iter_mut().find(|f| f.name == field.name) {
            Some(f) => *f = field,
            None => out.push(field),
        }
    }
    Ok(out)
}

fn is_zero(v: &Value) -> bool {
    match v {
        Value::Bool(b) => !b,
        Value::Int(n) => *n == 0,
        Value::Float(f) => *f == 0.0,
        Value::Null => true,
        Value::String(_) | Value::Enum(_) => false,
    }
}

// ---------------------------------------------------------------------------------------------
// Bytes

fn slice(b: &[u8], off: usize, len: usize) -> Option<&[u8]> {
    b.get(off..off.checked_add(len)?)
}
fn u8_at(b: &[u8], off: usize) -> Option<u8> {
    b.get(off).copied()
}
fn u16_at(b: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(slice(b, off, 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(slice(b, off, 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], off: usize) -> Option<u64> {
    Some(u64::from_le_bytes(slice(b, off, 8)?.try_into().ok()?))
}

/// ECMA-335 II.23.2 compressed unsigned integer: the value and its length.
fn compressed(b: &[u8], off: usize) -> Option<(u32, usize)> {
    let a = u8_at(b, off)? as u32;
    if a & 0x80 == 0 {
        Some((a, 1))
    } else if a & 0xC0 == 0x80 {
        Some((((a & 0x3F) << 8) | u8_at(b, off + 1)? as u32, 2))
    } else if a & 0xE0 == 0xC0 {
        let rest = slice(b, off + 1, 3)?;
        Some((
            ((a & 0x1F) << 24) | (rest[0] as u32) << 16 | (rest[1] as u32) << 8 | rest[2] as u32,
            4,
        ))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------------------------
// Metadata tables

const MODULE: usize = 0x00;
const TYPE_REF: usize = 0x01;
const TYPE_DEF: usize = 0x02;
const FIELD_PTR: usize = 0x03;
const FIELD: usize = 0x04;
const METHOD_PTR: usize = 0x05;
const METHOD_DEF: usize = 0x06;
const PARAM: usize = 0x08;
const INTERFACE_IMPL: usize = 0x09;
const MEMBER_REF: usize = 0x0A;
const CONSTANT: usize = 0x0B;
const DECL_SECURITY: usize = 0x0E;
const STAND_ALONE_SIG: usize = 0x11;
const EVENT: usize = 0x14;
const PROPERTY: usize = 0x17;
const MODULE_REF: usize = 0x1A;
const TYPE_SPEC: usize = 0x1B;
const ASSEMBLY: usize = 0x20;
const ASSEMBLY_REF: usize = 0x23;
const FILE: usize = 0x26;
const EXPORTED_TYPE: usize = 0x27;
const MANIFEST_RESOURCE: usize = 0x28;
const NESTED_CLASS: usize = 0x29;
const GENERIC_PARAM: usize = 0x2A;
const METHOD_SPEC: usize = 0x2B;
const GENERIC_PARAM_CONSTRAINT: usize = 0x2C;
/// Tables past this (the portable PDB ones) come after every table read here, so their row
/// sizes are never needed.
const KNOWN_TABLES: usize = 0x2D;

#[derive(Clone, Copy)]
enum Coded {
    TypeDefOrRef,
    HasConstant,
    HasCustomAttribute,
    HasFieldMarshal,
    HasDeclSecurity,
    MemberRefParent,
    HasSemantics,
    MethodDefOrRef,
    MemberForwarded,
    Implementation,
    CustomAttributeType,
    ResolutionScope,
    TypeOrMethodDef,
}

impl Coded {
    /// Tag bits and the tables it can point at (`usize::MAX` for unused tags).
    fn tables(self) -> (u32, &'static [usize]) {
        const NONE: usize = usize::MAX;
        match self {
            Coded::TypeDefOrRef => (2, &[TYPE_DEF, TYPE_REF, TYPE_SPEC]),
            Coded::HasConstant => (2, &[FIELD, PARAM, PROPERTY]),
            Coded::HasCustomAttribute => (
                5,
                &[
                    METHOD_DEF,
                    FIELD,
                    TYPE_REF,
                    TYPE_DEF,
                    PARAM,
                    INTERFACE_IMPL,
                    MEMBER_REF,
                    MODULE,
                    DECL_SECURITY,
                    PROPERTY,
                    EVENT,
                    STAND_ALONE_SIG,
                    MODULE_REF,
                    TYPE_SPEC,
                    ASSEMBLY,
                    ASSEMBLY_REF,
                    FILE,
                    EXPORTED_TYPE,
                    MANIFEST_RESOURCE,
                    GENERIC_PARAM,
                    GENERIC_PARAM_CONSTRAINT,
                    METHOD_SPEC,
                ],
            ),
            Coded::HasFieldMarshal => (1, &[FIELD, PARAM]),
            Coded::HasDeclSecurity => (2, &[TYPE_DEF, METHOD_DEF, ASSEMBLY]),
            Coded::MemberRefParent => (3, &[TYPE_DEF, TYPE_REF, MODULE_REF, METHOD_DEF, TYPE_SPEC]),
            Coded::HasSemantics => (1, &[EVENT, PROPERTY]),
            Coded::MethodDefOrRef => (1, &[METHOD_DEF, MEMBER_REF]),
            Coded::MemberForwarded => (1, &[FIELD, METHOD_DEF]),
            Coded::Implementation => (2, &[FILE, ASSEMBLY_REF, EXPORTED_TYPE]),
            Coded::CustomAttributeType => (3, &[NONE, NONE, METHOD_DEF, MEMBER_REF, NONE]),
            Coded::ResolutionScope => (2, &[MODULE, MODULE_REF, ASSEMBLY_REF, TYPE_REF]),
            Coded::TypeOrMethodDef => (1, &[TYPE_DEF, METHOD_DEF]),
        }
    }
}

#[derive(Clone, Copy)]
enum Col {
    U16,
    U32,
    Str,
    Guid,
    Blob,
    Table(usize),
    Coded(Coded),
}

/// Column layout of each table (ECMA-335 II.22), by table number.
fn schema(t: usize) -> &'static [Col] {
    use self::Coded as C;
    use Col::{Blob, Guid, Str, Table, U16, U32};
    match t {
        0x00 => &[U16, Str, Guid, Guid, Guid],
        0x01 => &[Col::Coded(C::ResolutionScope), Str, Str],
        0x02 => &[
            U32,
            Str,
            Str,
            Col::Coded(C::TypeDefOrRef),
            Table(FIELD),
            Table(METHOD_DEF),
        ],
        0x03 => &[Table(FIELD)],
        0x04 => &[U16, Str, Blob],
        0x05 => &[Table(METHOD_DEF)],
        0x06 => &[U32, U16, U16, Str, Blob, Table(PARAM)],
        0x07 => &[Table(PARAM)],
        0x08 => &[U16, U16, Str],
        0x09 => &[Table(TYPE_DEF), Col::Coded(C::TypeDefOrRef)],
        0x0A => &[Col::Coded(C::MemberRefParent), Str, Blob],
        0x0B => &[U16, Col::Coded(C::HasConstant), Blob],
        0x0C => &[
            Col::Coded(C::HasCustomAttribute),
            Col::Coded(C::CustomAttributeType),
            Blob,
        ],
        0x0D => &[Col::Coded(C::HasFieldMarshal), Blob],
        0x0E => &[U16, Col::Coded(C::HasDeclSecurity), Blob],
        0x0F => &[U16, U32, Table(TYPE_DEF)],
        0x10 => &[U32, Table(FIELD)],
        0x11 => &[Blob],
        0x12 => &[Table(TYPE_DEF), Table(EVENT)],
        0x13 => &[Table(EVENT)],
        0x14 => &[U16, Str, Col::Coded(C::TypeDefOrRef)],
        0x15 => &[Table(TYPE_DEF), Table(PROPERTY)],
        0x16 => &[Table(PROPERTY)],
        0x17 => &[U16, Str, Blob],
        0x18 => &[U16, Table(METHOD_DEF), Col::Coded(C::HasSemantics)],
        0x19 => &[
            Table(TYPE_DEF),
            Col::Coded(C::MethodDefOrRef),
            Col::Coded(C::MethodDefOrRef),
        ],
        0x1A => &[Str],
        0x1B => &[Blob],
        0x1C => &[U16, Col::Coded(C::MemberForwarded), Str, Table(MODULE_REF)],
        0x1D => &[U32, Table(FIELD)],
        0x1E => &[U32, U32],
        0x1F => &[U32],
        0x20 => &[U32, U16, U16, U16, U16, U32, Blob, Str, Str],
        0x21 => &[U32],
        0x22 => &[U32, U32, U32],
        0x23 => &[U16, U16, U16, U16, U32, Blob, Str, Str, Blob],
        0x24 => &[U32, Table(ASSEMBLY_REF)],
        0x25 => &[U32, U32, U32, Table(ASSEMBLY_REF)],
        0x26 => &[U32, Str, Blob],
        0x27 => &[U32, U32, Str, Str, Col::Coded(C::Implementation)],
        0x28 => &[U32, U32, Str, Col::Coded(C::Implementation)],
        0x29 => &[Table(TYPE_DEF), Table(TYPE_DEF)],
        0x2A => &[U16, U16, Col::Coded(C::TypeOrMethodDef), Str],
        0x2B => &[Col::Coded(C::MethodDefOrRef), Blob],
        0x2C => &[Table(GENERIC_PARAM), Col::Coded(C::TypeDefOrRef)],
        _ => &[],
    }
}

#[derive(Clone, Copy, Default)]
struct Table {
    rows: u32,
    /// Offset of the first row in the file.
    start: usize,
    row_size: usize,
    /// Each column's offset within a row and width.
    cols: [(u8, u8); 9],
}

struct Metadata<'a> {
    file: &'a [u8],
    /// Section table: (virtual address, virtual size, raw pointer, raw size).
    sections: Vec<(u32, u32, u32, u32)>,
    strings: &'a [u8],
    us: &'a [u8],
    blob: &'a [u8],
    tables: [Table; KNOWN_TABLES],
}

/// A row: table number and 1-based row index.
type Row = (usize, u32);

impl<'a> Metadata<'a> {
    fn parse(file: &'a [u8]) -> Option<Self> {
        if slice(file, 0, 2)? != b"MZ" {
            return None;
        }
        let pe = u32_at(file, 0x3C)? as usize;
        if slice(file, pe, 4)? != b"PE\0\0" {
            return None;
        }
        let coff = pe + 4;
        let n_sections = u16_at(file, coff + 2)? as usize;
        let opt_size = u16_at(file, coff + 16)? as usize;
        let opt = coff + 20;
        let (n_dirs_at, dirs_at) = match u16_at(file, opt)? {
            0x10B => (opt + 92, opt + 96),
            0x20B => (opt + 108, opt + 112),
            _ => return None,
        };
        if u32_at(file, n_dirs_at)? < 15 {
            return None;
        }
        let cli_rva = u32_at(file, dirs_at + 14 * 8)?;

        let mut sections = Vec::new();
        let sec_at = opt.checked_add(opt_size)?;
        for i in 0..n_sections.min(96) {
            let s = sec_at + i * 40;
            sections.push((
                u32_at(file, s + 12)?,
                u32_at(file, s + 8)?,
                u32_at(file, s + 20)?,
                u32_at(file, s + 16)?,
            ));
        }
        let mut md = Metadata {
            file,
            sections,
            strings: &[],
            us: &[],
            blob: &[],
            tables: [Table::default(); KNOWN_TABLES],
        };

        let cli = md.offset(cli_rva)?;
        let root = md.offset(u32_at(file, cli + 8)?)?;
        let root_size = u32_at(file, cli + 12)? as usize;
        let root_bytes = slice(file, root, root_size)?;
        if u32_at(root_bytes, 0)? != 0x424A_5342 {
            return None;
        }
        let ver_len = u32_at(root_bytes, 12)? as usize;
        let mut at = 16usize.checked_add(ver_len)?;
        let n_streams = u16_at(root_bytes, at + 2)?;
        at += 4;
        let mut tables_stream: Option<&[u8]> = None;
        for _ in 0..n_streams.min(16) {
            let off = u32_at(root_bytes, at)? as usize;
            let size = u32_at(root_bytes, at + 4)? as usize;
            let name_at = at + 8;
            let name_len = root_bytes
                .get(name_at..)?
                .iter()
                .take(32)
                .position(|&c| c == 0)?;
            let name = &root_bytes[name_at..name_at + name_len];
            at = name_at + (name_len + 4) / 4 * 4;
            let data = slice(root_bytes, off, size)?;
            match name {
                b"#~" => tables_stream = Some(data),
                b"#Strings" => md.strings = data,
                b"#US" => md.us = data,
                b"#Blob" => md.blob = data,
                // Unoptimised metadata (`#-`) can reorder rows through pointer tables; compilers
                // don't emit it for release builds.
                _ => {}
            }
        }
        let ts = tables_stream?;
        let stream_start = ts.as_ptr() as usize - file.as_ptr() as usize;
        md.read_tables(ts, stream_start)?;
        if md.tables[FIELD_PTR].rows > 0 || md.tables[METHOD_PTR].rows > 0 {
            return None;
        }
        Some(md)
    }

    fn read_tables(&mut self, ts: &[u8], stream_start: usize) -> Option<()> {
        let heap = u8_at(ts, 6)?;
        let valid = u64_at(ts, 8)?;
        let mut at = 24;
        let mut rows = [0u32; 64];
        for (t, r) in rows.iter_mut().enumerate() {
            if valid & (1 << t) != 0 {
                *r = u32_at(ts, at)?;
                at += 4;
            }
        }
        if heap & 0x40 != 0 {
            at += 4;
        }
        let str_w = if heap & 1 != 0 { 4 } else { 2 };
        let guid_w = if heap & 2 != 0 { 4 } else { 2 };
        let blob_w = if heap & 4 != 0 { 4 } else { 2 };
        let table_w = |t: usize| if rows[t] < 1 << 16 { 2 } else { 4 };
        let coded_w = |c: Coded| {
            let (bits, ts) = c.tables();
            let max = ts
                .iter()
                .filter_map(|&t| rows.get(t))
                .max()
                .copied()
                .unwrap_or(0);
            if max < 1 << (16 - bits) { 2 } else { 4 }
        };
        for t in 0..KNOWN_TABLES {
            if rows[t] == 0 {
                continue;
            }
            let mut table = Table {
                rows: rows[t],
                start: stream_start.checked_add(at)?,
                ..Default::default()
            };
            let mut off = 0usize;
            for (i, col) in schema(t).iter().enumerate() {
                let w = match *col {
                    Col::U16 => 2,
                    Col::U32 => 4,
                    Col::Str => str_w,
                    Col::Guid => guid_w,
                    Col::Blob => blob_w,
                    Col::Table(t) => table_w(t),
                    Col::Coded(c) => coded_w(c),
                };
                table.cols[i] = (off as u8, w as u8);
                off += w;
            }
            table.row_size = off;
            at = at.checked_add(off.checked_mul(rows[t] as usize)?)?;
            if at > ts.len() {
                return None;
            }
            self.tables[t] = table;
        }
        Some(())
    }

    /// File offset of an RVA.
    fn offset(&self, rva: u32) -> Option<usize> {
        self.sections
            .iter()
            .find_map(|&(va, vsize, raw, raw_size)| {
                let rel = rva.checked_sub(va)?;
                let _ = vsize;
                (rel < raw_size).then(|| raw as usize + rel as usize)
            })
    }

    fn rows(&self, t: usize) -> u32 {
        self.tables.get(t).map_or(0, |t| t.rows)
    }

    /// A column of a row, as a number.
    fn get(&self, (t, row): Row, col: usize) -> Option<u32> {
        let table = self.tables.get(t)?;
        if row == 0 || row > table.rows {
            return None;
        }
        let (off, w) = *table.cols.get(col)?;
        let at = table.start + (row as usize - 1) * table.row_size + off as usize;
        match w {
            2 => u16_at(self.file, at).map(u32::from),
            4 => u32_at(self.file, at),
            _ => None,
        }
    }

    fn coded(&self, row: Row, col: usize, c: Coded) -> Option<Row> {
        let v = self.get(row, col)?;
        let (bits, tables) = c.tables();
        let t = *tables.get((v & ((1 << bits) - 1)) as usize)?;
        (t != usize::MAX).then_some((t, v >> bits))
    }

    fn string(&self, row: Row, col: usize) -> Option<String> {
        let off = self.get(row, col)? as usize;
        let rest = self.strings.get(off..)?;
        let end = rest.iter().take(4096).position(|&c| c == 0)?;
        Some(String::from_utf8_lossy(&rest[..end]).into_owned())
    }

    fn blob(&self, row: Row, col: usize) -> Option<&'a [u8]> {
        let off = self.get(row, col)? as usize;
        let (len, n) = compressed(self.blob, off)?;
        slice(self.blob, off + n, len as usize)
    }

    /// A `ldstr` operand: a UTF-16 string in `#US`.
    fn user_string(&self, token: u32) -> Option<String> {
        if token >> 24 != 0x70 {
            return None;
        }
        let off = (token & 0x00FF_FFFF) as usize;
        let (len, n) = compressed(self.us, off)?;
        let bytes = slice(self.us, off + n, len as usize & !1)?;
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        Some(String::from_utf16_lossy(&units))
    }

    fn type_name(&self, row: Row) -> Option<String> {
        let name = self.string(row, 1)?;
        let ns = self.string(row, 2)?;
        Some(if ns.is_empty() {
            name
        } else {
            format!("{ns}.{name}")
        })
    }

    /// A type's full name as .NET writes it, with `+` before a nested type's name.
    fn full_name(&self, t: u32) -> Option<String> {
        let mut name = self.string((TYPE_DEF, t), 1)?;
        let mut cur = t;
        for _ in 0..MAX_DEPTH {
            let Some(outer) = self.enclosing(cur) else {
                let ns = self.string((TYPE_DEF, cur), 2)?;
                return Some(if ns.is_empty() {
                    name
                } else {
                    format!("{ns}.{name}")
                });
            };
            name = format!("{}+{name}", self.string((TYPE_DEF, outer), 1)?);
            cur = outer;
        }
        None
    }

    fn enclosing(&self, t: u32) -> Option<u32> {
        (1..=self.rows(NESTED_CLASS))
            .find(|&r| self.get((NESTED_CLASS, r), 0) == Some(t))
            .and_then(|r| self.get((NESTED_CLASS, r), 1))
    }

    fn find_type(&self, class: &str) -> Option<u32> {
        let short = class.rsplit(['.', '+']).next()?;
        (1..=self.rows(TYPE_DEF)).find(|&t| {
            self.string((TYPE_DEF, t), 1).as_deref() == Some(short)
                && self.full_name(t).as_deref() == Some(class)
        })
    }

    /// The base class, when it's defined in this DLL.
    fn base_of(&self, t: u32) -> Option<u32> {
        match self.coded((TYPE_DEF, t), 3, Coded::TypeDefOrRef)? {
            (TYPE_DEF, b) => Some(b),
            _ => None,
        }
    }

    /// A type's rows in a list column (fields: 4, methods: 5), which run to the next type's.
    fn range(&self, t: u32, col: usize, table: usize) -> std::ops::Range<u32> {
        let end_all = self.rows(table) + 1;
        let start = self.get((TYPE_DEF, t), col).unwrap_or(end_all).min(end_all);
        let end = if t < self.rows(TYPE_DEF) {
            self.get((TYPE_DEF, t + 1), col).unwrap_or(end_all)
        } else {
            end_all
        };
        start..end.clamp(start, end_all)
    }

    fn methods_of(&self, t: u32) -> std::ops::Range<u32> {
        self.range(t, 5, METHOD_DEF)
    }

    fn method_name(&self, m: u32) -> Option<String> {
        self.string((METHOD_DEF, m), 3)
    }

    fn owner_of_method(&self, m: u32) -> Option<u32> {
        (1..=self.rows(TYPE_DEF)).find(|&t| self.methods_of(t).contains(&m))
    }

    fn body(&self, m: u32) -> Option<&'a [u8]> {
        let rva = self.get((METHOD_DEF, m), 0)?;
        if rva == 0 {
            return None;
        }
        let at = self.offset(rva)?;
        let first = u8_at(self.file, at)?;
        let (start, size) = match first & 3 {
            2 => (at + 1, (first >> 2) as usize),
            3 => (
                at + 4 * ((u8_at(self.file, at + 1)? >> 4) as usize),
                u32_at(self.file, at + 4)? as usize,
            ),
            _ => return None,
        };
        if size > MAX_BODY {
            return None;
        }
        slice(self.file, start, size)
    }

    /// A field token's name and signature (a Field row, or a MemberRef to a field).
    fn field_ref(&self, token: u32) -> Option<(String, &'a [u8])> {
        let row = token_row(token)?;
        match row.0 {
            FIELD => Some((self.string(row, 1)?, self.blob(row, 2)?)),
            MEMBER_REF => Some((self.string(row, 1)?, self.blob(row, 2)?)),
            _ => None,
        }
    }

    /// What a call token names: (declaring type's full name, method name, signature, the
    /// MethodDef when it's in this DLL).
    fn callee(&self, token: u32) -> Option<(String, String, &'a [u8], Option<u32>)> {
        let mut row = token_row(token)?;
        if row.0 == METHOD_SPEC {
            row = self.coded(row, 0, Coded::MethodDefOrRef)?;
        }
        match row.0 {
            METHOD_DEF => {
                let owner = self.owner_of_method(row.1)?;
                Some((
                    self.full_name(owner)?,
                    self.string(row, 3)?,
                    self.blob(row, 4)?,
                    Some(row.1),
                ))
            }
            MEMBER_REF => {
                let parent = self.coded(row, 0, Coded::MemberRefParent)?;
                let owner = match parent.0 {
                    TYPE_REF => self.type_name(parent)?,
                    TYPE_DEF => self.full_name(parent.1)?,
                    _ => String::new(),
                };
                Some((owner, self.string(row, 1)?, self.blob(row, 2)?, None))
            }
            _ => None,
        }
    }

    /// A field signature's type.
    fn field_type(&self, sig: &[u8]) -> Option<Ty> {
        if u8_at(sig, 0)? != 0x06 {
            return None;
        }
        let mut at = 1;
        self.sig_type(sig, &mut at, 0)
    }

    fn sig_type(&self, sig: &[u8], at: &mut usize, depth: usize) -> Option<Ty> {
        if depth > MAX_DEPTH {
            return None;
        }
        let e = u8_at(sig, *at)?;
        *at += 1;
        Some(match e {
            0x02 => Ty::Bool,
            0x04..=0x0B => Ty::Int,
            0x0C => Ty::Float,
            0x0D => Ty::Double,
            0x0E => Ty::String,
            0x03 => Ty::Other("Char".into()),
            0x1C => Ty::Other("Object".into()),
            0x11 | 0x12 => {
                let t = self.sig_token(sig, at)?;
                match t {
                    (TYPE_DEF, d) if self.is_enum(d) => Ty::Enum(self.full_name(d)?),
                    (TYPE_DEF, d) => Ty::Other(self.full_name(d)?),
                    (TYPE_REF, _) => Ty::Other(self.type_name(t)?),
                    _ => Ty::Other("?".into()),
                }
            }
            0x15 => {
                let kind = u8_at(sig, *at)?;
                *at += 1;
                if kind != 0x11 && kind != 0x12 {
                    return None;
                }
                let t = self.sig_token(sig, at)?;
                let name = match t {
                    (TYPE_DEF, d) => self.full_name(d)?,
                    (TYPE_REF, _) => self.type_name(t)?,
                    _ => return None,
                };
                let (n, len) = compressed(sig, *at)?;
                *at += len;
                let mut args = Vec::new();
                for _ in 0..n.min(8) {
                    args.push(self.sig_type(sig, at, depth + 1)?);
                }
                if name == "System.Collections.Generic.List`1" && args.len() == 1 {
                    Ty::List(Box::new(args.remove(0)))
                } else {
                    let base = name.rsplit('.').next().unwrap_or(&name);
                    let base = base.split('`').next().unwrap_or(base);
                    let args: Vec<String> = args.iter().map(ty_name).collect();
                    Ty::Other(format!("{base}<{}>", args.join(", ")))
                }
            }
            0x1D => Ty::Other(format!(
                "{}[]",
                ty_name(&self.sig_type(sig, at, depth + 1)?)
            )),
            0x1F | 0x20 => {
                self.sig_token(sig, at)?;
                return self.sig_type(sig, at, depth + 1);
            }
            _ => return None,
        })
    }

    /// A TypeDefOrRefEncoded token in a signature.
    fn sig_token(&self, sig: &[u8], at: &mut usize) -> Option<Row> {
        let (v, len) = compressed(sig, *at)?;
        *at += len;
        let t = [TYPE_DEF, TYPE_REF, TYPE_SPEC]
            .get((v & 3) as usize)
            .copied()?;
        Some((t, v >> 2))
    }

    fn is_enum(&self, t: u32) -> bool {
        match self.coded((TYPE_DEF, t), 3, Coded::TypeDefOrRef) {
            Some(r @ (TYPE_REF, _)) => self.type_name(r).as_deref() == Some("System.Enum"),
            _ => false,
        }
    }

    /// The name of an enum's member with this value.
    fn enum_member(&self, enum_name: &str, value: i64) -> Option<String> {
        let t = self.find_type(enum_name)?;
        for f in self.range(t, 4, FIELD) {
            let Some(c) = (1..=self.rows(CONSTANT))
                .find(|&c| self.coded((CONSTANT, c), 1, Coded::HasConstant) == Some((FIELD, f)))
            else {
                continue;
            };
            let blob = self.blob((CONSTANT, c), 2)?;
            let v = match self.get((CONSTANT, c), 0)? & 0xFF {
                0x04 => *blob.first()? as i8 as i64,
                0x05 => *blob.first()? as i64,
                0x06 => u16_at(blob, 0)? as i16 as i64,
                0x07 => u16_at(blob, 0)? as i64,
                0x08 => u32_at(blob, 0)? as i32 as i64,
                0x09 => u32_at(blob, 0)? as i64,
                0x0A | 0x0B => u64_at(blob, 0)? as i64,
                _ => continue,
            };
            if v == value {
                return self.string((FIELD, f), 1);
            }
        }
        None
    }

    /// An IL constant as a value of the field's type.
    fn value(&self, raw: &Raw, ty: &Ty) -> Option<Value> {
        Some(match (raw, ty) {
            (Raw::Int(n), Ty::Bool) => Value::Bool(*n != 0),
            (Raw::Int(n), Ty::Int) => Value::Int(*n),
            (Raw::Int(n), Ty::Float | Ty::Double) => Value::Float(*n as f64),
            (Raw::Int(n), Ty::Enum(e)) => {
                self.enum_member(e, *n).map_or(Value::Int(*n), Value::Enum)
            }
            (Raw::Int(n), Ty::Other(_)) => Value::Int(*n),
            (Raw::Real(f), Ty::Float | Ty::Double) => Value::Float(*f),
            (Raw::Str(s), Ty::String) => Value::String(s.clone()),
            (Raw::Null, Ty::String | Ty::List(_) | Ty::Other(_)) => Value::Null,
            _ => return None,
        })
    }
}

fn token_row(token: u32) -> Option<Row> {
    let row = token & 0x00FF_FFFF;
    (row != 0).then_some(((token >> 24) as usize, row))
}

fn ty_name(t: &Ty) -> String {
    match t {
        Ty::Bool => "Bool".into(),
        Ty::Int => "Int".into(),
        Ty::Float => "Float".into(),
        Ty::Double => "Double".into(),
        Ty::String => "String".into(),
        Ty::Enum(n) | Ty::Other(n) => n.clone(),
        Ty::List(t) => format!("List<{}>", ty_name(t)),
    }
}

// ---------------------------------------------------------------------------------------------
// IL

/// A constant pushed by IL.
#[derive(Clone, Debug)]
enum Raw {
    Int(i64),
    Real(f64),
    Str(String),
    Null,
}

/// What the walk knows about a stack slot.
#[derive(Clone, Debug)]
enum Slot {
    This,
    Const(Raw),
    /// `ldflda` / `ldsflda`: the field's name and signature.
    FieldAddr(String, Option<Vec<u8>>),
    Unknown,
}

struct Look {
    key: String,
    field: String,
    sig: Option<Vec<u8>>,
    default: Option<Raw>,
    collection: bool,
}

/// A walk over method bodies that tracks the stack only as far as straight-line constant
/// pushes go: anything it doesn't model (branches, arithmetic, locals) forgets the stack, which
/// is enough for `Look` calls, whose arguments are pushed right before them.
struct Walk<'m, 'a> {
    md: &'m Metadata<'a>,
    looks: Vec<Look>,
    /// Constructor stores of a constant into a field of `this`: field name → constant.
    inits: HashMap<String, Raw>,
    visited: Vec<u32>,
}

impl<'m, 'a> Walk<'m, 'a> {
    fn new(md: &'m Metadata<'a>) -> Self {
        Walk {
            md,
            looks: Vec::new(),
            inits: HashMap::new(),
            visited: Vec::new(),
        }
    }

    fn method(&mut self, m: u32, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        if let Some(code) = self.md.body(m) {
            self.walk(code, depth);
        }
    }

    fn walk(&mut self, code: &[u8], depth: usize) {
        let md = self.md;
        let mut stack: Vec<Slot> = Vec::new();
        let mut at = 0;
        while at < code.len() {
            let op = code[at];
            at += 1;
            let tok = |at: usize| u32_at(code, at);
            let len = match op {
                0x00 => 0,
                0x02 => {
                    push(&mut stack, Slot::This);
                    0
                }
                0x14 => {
                    push(&mut stack, Slot::Const(Raw::Null));
                    0
                }
                0x15..=0x1E => {
                    push(&mut stack, Slot::Const(Raw::Int(op as i64 - 0x16)));
                    0
                }
                0x1F => {
                    let Some(v) = u8_at(code, at) else { return };
                    push(&mut stack, Slot::Const(Raw::Int(v as i8 as i64)));
                    1
                }
                0x20 => {
                    let Some(v) = tok(at) else { return };
                    push(&mut stack, Slot::Const(Raw::Int(v as i32 as i64)));
                    4
                }
                0x21 => {
                    let Some(v) = u64_at(code, at) else { return };
                    push(&mut stack, Slot::Const(Raw::Int(v as i64)));
                    8
                }
                0x22 => {
                    let Some(v) = tok(at) else { return };
                    push(&mut stack, Slot::Const(Raw::Real(f32::from_bits(v) as f64)));
                    4
                }
                0x23 => {
                    let Some(v) = u64_at(code, at) else { return };
                    push(&mut stack, Slot::Const(Raw::Real(f64::from_bits(v))));
                    8
                }
                0x72 => {
                    let s = tok(at).and_then(|t| md.user_string(t));
                    push(
                        &mut stack,
                        s.map_or(Slot::Unknown, |s| Slot::Const(Raw::Str(s))),
                    );
                    4
                }
                0x7C | 0x7F => {
                    if op == 0x7C {
                        stack.pop();
                    }
                    let f = tok(at).and_then(|t| md.field_ref(t));
                    let slot =
                        f.map_or(Slot::Unknown, |(n, s)| Slot::FieldAddr(n, Some(s.to_vec())));
                    push(&mut stack, slot);
                    4
                }
                0x7D => {
                    // stfld: a constant stored into `this`'s field is an initializer.
                    let value = stack.pop();
                    let obj = stack.pop();
                    if let (Some(Slot::Const(raw)), Some(Slot::This)) = (value, obj)
                        && let Some((name, _)) = tok(at).and_then(|t| md.field_ref(t))
                    {
                        self.inits.insert(name, raw);
                    }
                    4
                }
                // Loads the walk doesn't follow, kept as unknown slots so later arguments
                // still line up.
                0x03..=0x09 => {
                    push(&mut stack, Slot::Unknown);
                    0
                }
                0x0E | 0x11 => {
                    push(&mut stack, Slot::Unknown);
                    1
                }
                0x7E => {
                    push(&mut stack, Slot::Unknown);
                    4
                }
                0x7B => {
                    stack.pop();
                    push(&mut stack, Slot::Unknown);
                    4
                }
                0x25 => {
                    let top = stack.last().cloned().unwrap_or(Slot::Unknown);
                    push(&mut stack, top);
                    0
                }
                0x26 => {
                    stack.pop();
                    0
                }
                0x6B | 0x6C => {
                    // conv.r4 / conv.r8 of an integer constant.
                    match stack.last() {
                        Some(Slot::Const(Raw::Int(n))) => {
                            let n = *n as f64;
                            stack.pop();
                            stack.push(Slot::Const(Raw::Real(n)));
                        }
                        _ => stack.clear(),
                    }
                    0
                }
                0x8C => 4, // box keeps the value for what follows.
                0x28 | 0x6F | 0x73 => {
                    let Some(t) = tok(at) else { return };
                    self.call(op, t, &mut stack, depth);
                    4
                }
                _ => {
                    stack.clear();
                    match operand_len(op, code, at) {
                        Some(n) => n,
                        None => return,
                    }
                }
            };
            at += len;
        }
    }

    fn call(&mut self, op: u8, token: u32, stack: &mut Vec<Slot>, depth: usize) {
        let md = self.md;
        let Some((owner, name, sig, def)) = md.callee(token) else {
            stack.clear();
            return;
        };
        let Some((has_this, params, returns)) = method_sig(sig) else {
            stack.clear();
            return;
        };
        let n = params as usize;
        if name == "Look" && owner.starts_with("Verse.Scribe_") && n >= 2 && stack.len() >= 2 {
            let base = stack.len().saturating_sub(n);
            let args = &stack[base..];
            // Arguments the walk lost (before a branch) count from the end; the field and key
            // come first, so they must both be there.
            if args.len() == n
                && let (Slot::FieldAddr(field, fsig), Slot::Const(Raw::Str(key))) =
                    (&args[0], &args[1])
            {
                let values = owner == "Verse.Scribe_Values";
                let default = match args.get(2) {
                    Some(Slot::Const(raw)) if values => Some(raw.clone()),
                    _ => None,
                };
                self.looks.push(Look {
                    key: key.clone(),
                    field: field.clone(),
                    sig: fsig.clone(),
                    default,
                    collection: owner == "Verse.Scribe_Collections",
                });
            }
        }
        // Follow calls into this DLL's own `ExposeData` (a base class's, say).
        if name == "ExposeData"
            && let Some(m) = def
            && !self.visited.contains(&m)
        {
            self.visited.push(m);
            self.method(m, depth + 1);
        }
        let pops = n + usize::from(has_this && op != 0x73);
        if stack.len() < pops {
            stack.clear();
        } else {
            stack.truncate(stack.len() - pops);
        }
        if returns || op == 0x73 {
            stack.push(Slot::Unknown);
        }
    }
}

/// Pushes a slot, forgetting the stack instead of growing it past what any `Look` needs.
fn push(stack: &mut Vec<Slot>, s: Slot) {
    if stack.len() < 64 {
        stack.push(s);
    } else {
        stack.clear();
    }
}

/// A method signature's (has `this`, parameter count, returns a value).
fn method_sig(sig: &[u8]) -> Option<(bool, u32, bool)> {
    let conv = u8_at(sig, 0)?;
    let mut at = 1;
    if conv & 0x10 != 0 {
        at += compressed(sig, at)?.1;
    }
    let (params, n) = compressed(sig, at)?;
    at += n;
    // Skip custom modifiers before the return type.
    while matches!(u8_at(sig, at)?, 0x1F | 0x20) {
        at += 1 + compressed(sig, at + 1)?.1;
    }
    Some((conv & 0x20 != 0, params, u8_at(sig, at)? != 0x01))
}

/// The operand length of an opcode the walk doesn't model, or `None` for an unknown opcode.
fn operand_len(op: u8, code: &[u8], at: usize) -> Option<usize> {
    Some(match op {
        0x0E..=0x13 | 0x2B..=0x37 | 0xDE => 1,
        0x01..=0x0D | 0x14..=0x1E | 0x25 | 0x26 | 0x2A | 0x46..=0x6E | 0x76 | 0x7A => 0,
        0x82..=0x8B | 0x8E | 0x90..=0xA2 | 0xB3..=0xBA | 0xC3 | 0xD1..=0xDC | 0xDF | 0xE0 => 0,
        0x1F => 1,
        0x20 | 0x22 => 4,
        0x21 | 0x23 => 8,
        0x27..=0x29 | 0x38..=0x44 | 0x6F..=0x75 | 0x79 | 0x7B..=0x81 | 0x8C | 0x8D | 0x8F => 4,
        0xA3..=0xA5 | 0xC2 | 0xC6 | 0xD0 | 0xDD => 4,
        0x45 => 4 + 4 * (u32_at(code, at)? as usize).min(MAX_BODY),
        0xFE => {
            1 + match u8_at(code, at)? {
                0x00..=0x05 | 0x0F | 0x11 | 0x13 | 0x14 | 0x17 | 0x18 | 0x1A | 0x1D | 0x1E => 0,
                0x12 | 0x19 => 1,
                0x09..=0x0E => 2,
                0x06 | 0x07 | 0x15 | 0x16 | 0x1C => 4,
                _ => return None,
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &[u8] = include_bytes!("../../tests/fixtures/settings_dll/Fixture.dll");

    fn field<'f>(fields: &'f [Field], key: &str) -> &'f Field {
        fields
            .iter()
            .find(|f| f.name == key)
            .unwrap_or_else(|| panic!("no {key} in {fields:?}"))
    }

    #[test]
    fn reads_every_setting_with_its_type_and_default() {
        let fields = defaults(FIXTURE, "Fixture.MadeUpSettings").unwrap();
        let keys: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            keys,
            [
                "baseFlag",
                "enabled",
                "maxRaid",
                "minRaid",
                "offsetKey",
                "chance",
                "scale",
                "greeting",
                "nickname",
                "mode",
                "big",
                "tags"
            ]
        );
        let check = |key: &str, ty: Ty, default: Option<Value>| {
            let f = field(&fields, key);
            assert_eq!((&f.ty, &f.default), (&ty, &default), "{key}");
        };
        check("baseFlag", Ty::Bool, Some(Value::Bool(true)));
        check("enabled", Ty::Bool, Some(Value::Bool(true)));
        check("maxRaid", Ty::Int, Some(Value::Int(12)));
        check("offsetKey", Ty::Int, Some(Value::Int(-5)));
        check("chance", Ty::Float, Some(Value::Float(0.25)));
        check("scale", Ty::Double, Some(Value::Float(1.5)));
        check("greeting", Ty::String, Some(Value::String("hello".into())));
        check("nickname", Ty::String, Some(Value::Null));
        check(
            "mode",
            Ty::Enum("Fixture.RaidMode".into()),
            Some(Value::Enum("Normal".into())),
        );
        check("big", Ty::Int, Some(Value::Int(5_000_000_000)));
        // A list has no default in `Look`, and its initializer is a `new`, not a constant.
        check("tags", Ty::List(Box::new(Ty::String)), None);
        assert_eq!(field(&fields, "offsetKey").field, "offset");
    }

    #[test]
    fn falls_back_to_the_field_initializer() {
        // `Look(ref minRaid, "minRaid")` passes 0; the constructor sets 3.
        let fields = defaults(FIXTURE, "Fixture.MadeUpSettings").unwrap();
        assert_eq!(field(&fields, "minRaid").default, Some(Value::Int(3)));
    }

    #[test]
    fn a_missing_class_or_a_non_dotnet_file_is_an_error() {
        assert!(
            defaults(FIXTURE, "Fixture.NoSuchSettings")
                .unwrap_err()
                .contains("no class")
        );
        assert!(defaults(b"not a dll at all", "Fixture.MadeUpSettings").is_err());
        assert!(defaults(&[], "X").is_err());
    }

    #[test]
    fn never_panics_on_damaged_input() {
        for len in (0..FIXTURE.len()).step_by(7) {
            let _ = defaults(&FIXTURE[..len], "Fixture.MadeUpSettings");
        }
        // A fixed pseudo-random sequence of bit flips, so a failure reproduces.
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..3000 {
            let mut bytes = FIXTURE.to_vec();
            for _ in 0..1 + next() % 8 {
                let i = (next() as usize) % bytes.len();
                bytes[i] ^= 1 << (next() % 8);
            }
            let _ = defaults(&bytes, "Fixture.MadeUpSettings");
        }
    }
}
