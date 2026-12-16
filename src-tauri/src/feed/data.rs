//! Data files from one kind to another: CSV, TSV, spreadsheets (XLSX, XLS, ODS), JSON, YAML
//! and XML, where the change makes sense.
//!
//! Everything is read into one of two shapes first. Tables (CSV, TSV and every sheet of a
//! workbook) are rows of cells under a row of names. Trees (JSON, YAML and XML) are JSON
//! values. A table becomes a tree as a list of things keyed by the names; a tree becomes a
//! table when it holds a list of things, with names inside names joined by a dot.
//!
//! XML is read the usual way: attributes become "@name", the words inside an element that
//! also has other parts become "#text", and an element that repeats becomes a list.

// The coordinator wires these into the actions list; until then only the tests reach them.

use super::naming::{self, Pending, write_new};
use super::office::{OfficeKind, sniff_office};
use super::tables::{self, Cell};
use super::{Ctx, Fail, Outcome, Res, fail};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::Path;

/// Files are held in memory: refuse the very big ones.
const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// A spreadsheet holds at most this many rows and columns.
const XLSX_ROWS: usize = 1_048_576;
const XLSX_COLS: usize = 16_384;
/// Deeper trees than this are refused (they only come from broken or hostile files).
const MAX_DEPTH: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DataKind {
    Csv,
    Tsv,
    Xlsx,
    Xls,
    Ods,
    Json,
    Yaml,
    Xml,
}

/// What a file of each kind can become, as (value, label) for a choice. The best first.
pub fn targets_for(kind: DataKind) -> &'static [(&'static str, &'static str)] {
    match kind {
        DataKind::Csv => &[("xlsx", "Excel"), ("json", "JSON"), ("tsv", "TSV"), ("yaml", "YAML"), ("xml", "XML")],
        DataKind::Tsv => &[("csv", "CSV"), ("xlsx", "Excel"), ("json", "JSON"), ("yaml", "YAML"), ("xml", "XML")],
        DataKind::Xlsx => &[("csv", "CSV"), ("json", "JSON"), ("tsv", "TSV"), ("yaml", "YAML"), ("xml", "XML")],
        DataKind::Xls | DataKind::Ods => &[("xlsx", "Excel"), ("csv", "CSV"), ("json", "JSON"), ("tsv", "TSV"), ("yaml", "YAML"), ("xml", "XML")],
        DataKind::Json => &[("csv", "CSV"), ("xlsx", "Excel"), ("yaml", "YAML"), ("xml", "XML"), ("tsv", "TSV")],
        DataKind::Yaml => &[("json", "JSON"), ("csv", "CSV"), ("xlsx", "Excel"), ("xml", "XML")],
        DataKind::Xml => &[("json", "JSON"), ("yaml", "YAML"), ("csv", "CSV"), ("xlsx", "Excel")],
    }
}

// ---------- What kind of data is this ----------

fn has_ext(path: &Path, exts: &[&str]) -> bool {
    path.extension().and_then(|e| e.to_str()).map(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x))).unwrap_or(false)
}

const OLE_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// Say what kind of data the file holds. `head` is the start of the file. Workbooks are told
/// apart by what is inside them; text by its first bytes, and by its name where text looks
/// alike (a table and YAML are plain text inside).
pub fn sniff(path: &Path, head: &[u8]) -> Option<DataKind> {
    if head.starts_with(b"PK\x03\x04") || head.starts_with(&OLE_MAGIC) {
        return match sniff_office(path)? {
            OfficeKind::Xlsx => Some(DataKind::Xlsx),
            OfficeKind::Xls => Some(DataKind::Xls),
            OfficeKind::Ods => Some(DataKind::Ods),
            _ => None,
        };
    }
    if head.is_empty() || head.contains(&0) {
        return None;
    }
    let text = tables::decode(&head[..head.len().min(8192)]);
    let start = text.trim_start_matches('\u{feff}').trim_start();
    if has_ext(path, &["yaml", "yml"]) {
        return Some(DataKind::Yaml);
    }
    if has_ext(path, &["csv", "tsv", "tab"]) {
        return Some(if tables::find_separator(&text) == '\t' { DataKind::Tsv } else { DataKind::Csv });
    }
    if start.starts_with('<') {
        return match root_name(start) {
            Some(name) if !name.eq_ignore_ascii_case("svg") && !name.eq_ignore_ascii_case("html") => Some(DataKind::Xml),
            _ => None,
        };
    }
    if has_ext(path, &["json", "geojson", "jsonc", "webmanifest"]) || (path.extension().is_none() && (start.starts_with('{') || start.starts_with('['))) {
        return Some(DataKind::Json);
    }
    None
}

/// The name of the first element of XML text, after the declaration, comments and doctype.
/// None when this is not XML (or is HTML written without a closing slash anywhere).
fn root_name(text: &str) -> Option<String> {
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if let Some(r) = rest.strip_prefix("<?") {
            rest = &r[r.find("?>")? + 2..];
        } else if let Some(r) = rest.strip_prefix("<!--") {
            rest = &r[r.find("-->")? + 3..];
        } else if rest.len() >= 9 && rest[..9].eq_ignore_ascii_case("<!doctype") {
            if rest[9..].trim_start().to_ascii_lowercase().starts_with("html") {
                return Some("html".into());
            }
            rest = &rest[rest.find('>')? + 1..];
        } else if let Some(r) = rest.strip_prefix('<') {
            let name: String = r.chars().take_while(|c| !c.is_whitespace() && !matches!(c, '>' | '/')).collect();
            let first = name.chars().next()?;
            if !(first.is_alphabetic() || first == '_') {
                return None;
            }
            return Some(name.rsplit(':').next().unwrap_or(&name).to_string());
        } else {
            return None;
        }
    }
}

// ---------- Two shapes ----------

/// One table: the names of the columns and the rows under them. Cells are JSON values:
/// numbers, true or false, text, or null for nothing.
struct Sheet {
    name: String,
    head: Vec<String>,
    rows: Vec<Vec<Value>>,
}

enum Data {
    Tables(Vec<Sheet>),
    Tree(Value),
}

fn read_bytes(path: &Path) -> Res<Vec<u8>> {
    if std::fs::metadata(path)?.len() > MAX_BYTES {
        return fail("That file is too big for me to read.");
    }
    Ok(std::fs::read(path)?)
}

fn read_text(path: &Path) -> Res<String> {
    let text = tables::decode(&read_bytes(path)?);
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9.0e15 { Value::from(n as i64) } else { serde_json::Number::from_f64(n).map(Value::Number).unwrap_or(Value::Null) }
}

fn cell_value(raw: &str) -> Value {
    match tables::cell_of(raw) {
        Cell::Empty => Value::Null,
        Cell::Number(n) => number(n),
        Cell::Bool(b) => Value::Bool(b),
        Cell::Text(t) => Value::String(t.to_string()),
    }
}

/// Names for the columns: empty ones get "column 3", repeated ones "name 2".
fn names_of(raw: Vec<String>) -> Vec<String> {
    let mut seen = HashMap::<String, u32>::new();
    raw.into_iter()
        .enumerate()
        .map(|(i, name)| {
            let name = name.trim().to_string();
            let name = if name.is_empty() { format!("column {}", i + 1) } else { name };
            let n = seen.entry(name.clone()).or_insert(0);
            *n += 1;
            if *n == 1 { name } else { format!("{name} {n}") }
        })
        .collect()
}

/// A grid of cells (the first row holds the names) as a sheet. None when there is nothing.
fn sheet_of(name: String, mut grid: Vec<Vec<Value>>) -> Option<Sheet> {
    let empty = |v: &Value| v.is_null() || v.as_str().map(|s| s.trim().is_empty()).unwrap_or(false);
    grid.retain(|r| r.iter().any(|c| !empty(c)));
    if grid.is_empty() {
        return None;
    }
    let width = grid.iter().map(|r| r.iter().rposition(|c| !empty(c)).map(|p| p + 1).unwrap_or(0)).max().unwrap_or(0);
    for r in &mut grid {
        r.resize(width, Value::Null);
    }
    let head = names_of(grid.remove(0).into_iter().map(|v| text_of(&v)).collect());
    Some(Sheet { name, head, rows: grid })
}

fn read_csv(path: &Path, stem: &str) -> Res<Data> {
    let text = read_text(path)?;
    let rows = tables::parse_csv(&text, tables::find_separator(&text));
    let grid = rows.into_iter().map(|r| r.iter().map(|c| cell_value(c)).collect()).collect();
    match sheet_of(stem.to_string(), grid) {
        Some(s) => Ok(Data::Tables(vec![s])),
        None => fail("This table is empty."),
    }
}

fn excel_value(d: &calamine::Data) -> Value {
    use calamine::Data as D;
    match d {
        D::Empty => Value::Null,
        D::String(s) => cell_text_value(s),
        D::Int(i) => Value::from(*i),
        D::Float(f) => number(*f),
        D::Bool(b) => Value::Bool(*b),
        D::DateTime(dt) => {
            if dt.is_duration() {
                let total = (dt.as_f64() * 86400.0).round() as i64;
                return Value::String(format!("{}:{:02}:{:02}", total / 3600, (total % 3600) / 60, total % 60));
            }
            let (y, mo, d, h, mi, s, _) = dt.to_ymd_hms_milli();
            let has_time = h != 0 || mi != 0 || s != 0;
            Value::String(if dt.as_f64() < 1.0 && has_time {
                format!("{h:02}:{mi:02}:{s:02}")
            } else if has_time {
                format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}")
            } else {
                format!("{y:04}-{mo:02}-{d:02}")
            })
        }
        D::DateTimeIso(s) | D::DurationIso(s) => Value::String(s.clone()),
        D::Error(e) => Value::String(format!("{e}")),
    }
}

/// Text in a spreadsheet stays text, even when it looks like a number.
fn cell_text_value(s: &str) -> Value {
    if s.trim().is_empty() { Value::Null } else { Value::String(s.to_string()) }
}

fn read_workbook(path: &Path, ctx: &Ctx) -> Res<Data> {
    use calamine::Reader;
    if std::fs::metadata(path)?.len() > MAX_BYTES {
        return fail("That file is too big for me to read.");
    }
    let mut book = calamine::open_workbook_auto(path).map_err(|e| {
        let m = e.to_string().to_lowercase();
        if m.contains("password") || m.contains("encrypt") {
            Fail::Msg("This spreadsheet is locked with a password.".into())
        } else {
            Fail::Msg("I could not read this spreadsheet. It may be damaged.".into())
        }
    })?;
    let names = book.sheet_names().to_vec();
    let mut sheets = Vec::new();
    for (i, name) in names.iter().enumerate() {
        ctx.tick(0.05 + 0.35 * i as f32 / names.len().max(1) as f32, "Reading the sheets")?;
        let Ok(range) = book.worksheet_range(name) else { continue };
        let grid: Vec<Vec<Value>> = range.rows().map(|r| r.iter().map(excel_value).collect()).collect();
        if let Some(s) = sheet_of(name.clone(), grid) {
            sheets.push(s);
        }
    }
    if sheets.is_empty() {
        return fail("This spreadsheet is empty.");
    }
    Ok(Data::Tables(sheets))
}

fn read_json(path: &Path) -> Res<Data> {
    let text = read_text(path)?;
    let value: Value = serde_json::from_str(&text).map_err(|e| Fail::Msg(format!("This is not valid JSON. Line {}, column {}.", e.line(), e.column())))?;
    Ok(Data::Tree(value))
}

fn read_yaml(path: &Path) -> Res<Data> {
    let text = read_text(path)?;
    let value: Value = serde_yaml_ng::from_str(&text).map_err(|e| match e.location() {
        Some(at) => Fail::Msg(format!("This is not valid YAML. Line {}, column {}.", at.line(), at.column())),
        None => Fail::Msg("This is not valid YAML.".into()),
    })?;
    Ok(Data::Tree(value))
}

// ---------- XML in ----------

/// Words with the five XML entities and number references read.
fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find(';').filter(|j| *j <= 10) {
            Some(j) => {
                let name = &after[..j];
                let c = match name {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ => name
                        .strip_prefix("#x")
                        .or_else(|| name.strip_prefix("#X"))
                        .and_then(|h| u32::from_str_radix(h, 16).ok())
                        .or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))
                        .and_then(char::from_u32),
                };
                match c {
                    Some(c) => out.push(c),
                    None => out.push_str(&rest[i..i + 2 + j]),
                }
                rest = &after[j + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// An element being read: its attributes and parts, and its words.
struct Open {
    name: String,
    map: Map<String, Value>,
    text: String,
}

impl Open {
    fn new(e: &quick_xml::events::BytesStart) -> Self {
        let name = e.name().as_ref().to_string();
        let mut map = Map::new();
        for a in e.attributes().flatten() {
            let key = format!("@{}", a.key.as_ref());
            map.insert(key, Value::String(unescape(&a.value)));
        }
        Open { name, map, text: String::new() }
    }

    /// The element as a value: its words alone when it has nothing else.
    fn finish(self) -> Value {
        let text = self.text.trim().to_string();
        if self.map.is_empty() {
            return if text.is_empty() { Value::Null } else { Value::String(text) };
        }
        let mut map = self.map;
        if !text.is_empty() {
            map.insert("#text".into(), Value::String(text));
        }
        Value::Object(map)
    }

    /// Add a part. A name seen again turns into a list.
    fn add(&mut self, name: String, value: Value) {
        match self.map.get_mut(&name) {
            Some(Value::Array(list)) => list.push(value),
            Some(first) => {
                let first = std::mem::take(first);
                self.map.insert(name, Value::Array(vec![first, value]));
            }
            None => {
                self.map.insert(name, value);
            }
        }
    }
}

fn parse_xml(text: &str) -> Res<Value> {
    use quick_xml::events::Event;
    let bad = || Fail::Msg("This is not valid XML.".into());
    let mut reader = quick_xml::Reader::from_str(text);
    let mut stack: Vec<Open> = Vec::new();
    let mut root: Option<(String, Value)> = None;
    let close = |stack: &mut Vec<Open>, root: &mut Option<(String, Value)>, el: Open| {
        let name = el.name.clone();
        let value = el.finish();
        match stack.last_mut() {
            Some(parent) => parent.add(name, value),
            None => *root = Some((name, value)),
        }
    };
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if stack.len() >= MAX_DEPTH {
                    return fail("This XML is nested too deep for me.");
                }
                stack.push(Open::new(&e));
            }
            Ok(Event::Empty(e)) => {
                let el = Open::new(&e);
                close(&mut stack, &mut root, el);
            }
            Ok(Event::End(_)) => {
                let el = stack.pop().ok_or_else(bad)?;
                close(&mut stack, &mut root, el);
            }
            Ok(Event::Text(t)) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.xml10_content());
                }
            }
            Ok(Event::CData(t)) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.xml10_content());
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if let Some(top) = stack.last_mut() {
                    let s = match r.resolve_char_ref() {
                        Ok(Some(c)) => c.to_string(),
                        _ => unescape(&format!("&{};", &*r)),
                    };
                    top.text.push_str(&s);
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return Err(bad()),
        }
    }
    if !stack.is_empty() {
        return Err(bad());
    }
    let (name, value) = root.ok_or_else(|| Fail::Msg("This XML is empty.".into()))?;
    let mut top = Map::new();
    top.insert(name, value);
    Ok(Value::Object(top))
}

fn read_xml(path: &Path) -> Res<Data> {
    Ok(Data::Tree(parse_xml(&read_text(path)?)?))
}

// ---------- XML out ----------

/// A name that is allowed for an XML element: letters, digits, `-`, `_` and `.`, not starting
/// with a digit, a dot, a dash or "xml".
fn element_name(key: &str) -> String {
    let mut s: String = key.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' }).collect();
    let starts_badly = s.chars().next().map(|c| c.is_ascii_digit() || matches!(c, '-' | '.')).unwrap_or(true);
    if starts_badly || s.to_ascii_lowercase().starts_with("xml") {
        s.insert(0, '_');
    }
    s
}

fn escape_xml(s: &str, attr: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            // Characters XML 1.0 does not allow are left out.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

fn scalar_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn write_element(out: &mut String, name: &str, value: &Value, depth: usize) {
    let pad = "  ".repeat(depth);
    match value {
        Value::Array(list) => {
            for item in list {
                write_element(out, name, item, depth);
            }
        }
        Value::Object(map) => {
            let tag = element_name(name);
            out.push_str(&pad);
            out.push('<');
            out.push_str(&tag);
            let mut kids = Vec::new();
            let mut text = None;
            for (k, v) in map {
                if let Some(attr) = k.strip_prefix('@').filter(|a| !a.is_empty() && !v.is_object() && !v.is_array()) {
                    out.push_str(&format!(" {}=\"{}\"", element_name(attr), escape_xml(&scalar_text(v), true)));
                } else if k == "#text" && !v.is_object() && !v.is_array() {
                    text = Some(scalar_text(v));
                } else {
                    kids.push((k, v));
                }
            }
            if kids.is_empty() {
                match text {
                    Some(t) => out.push_str(&format!(">{}</{tag}>\n", escape_xml(&t, false))),
                    None => out.push_str("/>\n"),
                }
                return;
            }
            out.push_str(">\n");
            if let Some(t) = text {
                out.push_str(&format!("{pad}  {}\n", escape_xml(&t, false)));
            }
            for (k, v) in kids {
                write_element(out, k, v, depth + 1);
            }
            out.push_str(&format!("{pad}</{tag}>\n"));
        }
        Value::Null => out.push_str(&format!("{pad}<{}/>\n", element_name(name))),
        scalar => {
            let tag = element_name(name);
            out.push_str(&format!("{pad}<{tag}>{}</{tag}>\n", escape_xml(&scalar_text(scalar), false)));
        }
    }
}

/// A tree as XML. A thing with one name at the top keeps that name for the root; anything
/// else goes inside `<root>`, and a list at the top becomes `<item>` elements.
fn to_xml(value: &Value) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    match value {
        Value::Object(map) if map.len() == 1 && !map.values().next().map(Value::is_array).unwrap_or(false) => {
            let (k, v) = map.iter().next().unwrap();
            write_element(&mut out, k, v, 0);
        }
        Value::Array(list) => {
            let mut root = Map::new();
            root.insert("item".into(), Value::Array(list.clone()));
            write_element(&mut out, "root", &Value::Object(root), 0);
        }
        other => write_element(&mut out, "root", other, 0),
    }
    out
}

// ---------- Between the shapes ----------

fn text_of(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

/// A sheet as a list of things keyed by the column names.
fn sheet_to_list(sheet: &Sheet) -> Value {
    Value::Array(
        sheet
            .rows
            .iter()
            .map(|row| Value::Object(sheet.head.iter().cloned().zip(row.iter().cloned()).collect::<Map<String, Value>>()))
            .collect(),
    )
}

/// Tables as a tree: one sheet is a list; several are a thing keyed by sheet name.
fn tables_to_tree(sheets: &[Sheet]) -> Value {
    match sheets {
        [one] => sheet_to_list(one),
        many => Value::Object(many.iter().map(|s| (s.name.clone(), sheet_to_list(s))).collect()),
    }
}

/// Tables for XML: rows as `<row>` elements, in `<table>` or, for several sheets, in
/// `<workbook>` with one element for each sheet.
fn tables_to_xml_tree(sheets: &[Sheet]) -> Value {
    let rows = |s: &Sheet| {
        let mut m = Map::new();
        m.insert("row".into(), sheet_to_list(s));
        Value::Object(m)
    };
    let mut top = Map::new();
    match sheets {
        [one] => {
            top.insert("table".into(), rows(one));
        }
        many => {
            top.insert("workbook".into(), Value::Object(many.iter().map(|s| (element_name(&s.name), rows(s))).collect()));
        }
    }
    Value::Object(top)
}

/// Every value under `v` with its name: things inside things get names with a dot.
fn flatten(prefix: &str, v: &Value, out: &mut Vec<(String, Value)>) {
    match v {
        Value::Object(o) if !o.is_empty() => {
            for (k, x) in o {
                flatten(&if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") }, x, out);
            }
        }
        Value::Array(_) | Value::Object(_) => out.push((prefix.to_string(), Value::String(v.to_string()))),
        scalar => out.push((prefix.to_string(), scalar.clone())),
    }
}

/// A list of things as a sheet: one row for each, one column for each name.
fn list_to_sheet(name: &str, list: &[Value]) -> Option<Sheet> {
    if list.is_empty() {
        return None;
    }
    if list.iter().all(Value::is_array) {
        // A list of lists is a table already; the first one holds the names.
        let grid = list.iter().map(|r| r.as_array().unwrap().iter().map(|v| if v.is_object() || v.is_array() { Value::String(v.to_string()) } else { v.clone() }).collect()).collect();
        return sheet_of(name.to_string(), grid);
    }
    let mut head: Vec<String> = Vec::new();
    let mut index = HashMap::<String, usize>::new();
    let mut flat_rows = Vec::with_capacity(list.len());
    for item in list {
        let mut flat = Vec::new();
        match item {
            Value::Object(_) => flatten("", item, &mut flat),
            other => flatten("value", other, &mut flat),
        }
        for (k, _) in &flat {
            if !index.contains_key(k) {
                index.insert(k.clone(), head.len());
                head.push(k.clone());
            }
        }
        flat_rows.push(flat);
    }
    let rows = flat_rows
        .into_iter()
        .map(|flat| {
            let mut row = vec![Value::Null; head.len()];
            for (k, v) in flat {
                row[index[&k]] = v;
            }
            row
        })
        .collect();
    Some(Sheet { name: name.to_string(), head, rows })
}

/// A tree as tables. A list is one table; a thing whose parts are all lists is one table for
/// each part (a workbook saved as JSON); a single thing, or a thing holding one list deeper
/// down (such as XML with repeated rows), gives that list, or a table of one row.
fn tree_to_tables(value: &Value, stem: &str) -> Res<Vec<Sheet>> {
    let none = || Fail::Msg("I need a list of things to make a table.".into());
    match value {
        Value::Array(list) => list_to_sheet(stem, list).map(|s| vec![s]).ok_or_else(|| Fail::Msg("The list in this file is empty.".into())),
        Value::Object(map) if !map.is_empty() && map.values().all(Value::is_array) && map.len() > 1 => {
            let sheets: Vec<Sheet> = map.iter().filter_map(|(k, v)| list_to_sheet(k, v.as_array().unwrap())).collect();
            if sheets.is_empty() { Err(none()) } else { Ok(sheets) }
        }
        Value::Object(map) => {
            // Walk down single paths (root > rows > row) to the first list.
            let mut at = value;
            for _ in 0..8 {
                match at {
                    Value::Object(m) if m.len() == 1 => at = m.values().next().unwrap(),
                    // Of several parts, the one list (rows beside a title or attributes).
                    Value::Object(m) if m.values().filter(|v| v.is_array()).count() == 1 => at = m.values().find(|v| v.is_array()).unwrap(),
                    _ => break,
                }
            }
            if let Value::Array(list) = at {
                if let Some(s) = list_to_sheet(stem, list) {
                    return Ok(vec![s]);
                }
            }
            if map.is_empty() {
                return Err(none());
            }
            list_to_sheet(stem, std::slice::from_ref(value)).map(|s| vec![s]).ok_or_else(none)
        }
        _ => Err(none()),
    }
}

// ---------- Writing ----------

fn write_delimited(sheet: &Sheet, sep: char) -> String {
    let mut out = String::new();
    let line = |out: &mut String, cells: &mut dyn Iterator<Item = String>| {
        for (i, cell) in cells.enumerate() {
            if i > 0 {
                out.push(sep);
            }
            if cell.contains([sep, '"', '\n', '\r']) || (sep == ',' && (cell.starts_with(' ') || cell.ends_with(' '))) {
                out.push('"');
                out.push_str(&cell.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(&cell);
            }
        }
        out.push('\n');
    };
    line(&mut out, &mut sheet.head.iter().cloned());
    for row in &sheet.rows {
        line(&mut out, &mut row.iter().map(text_of));
    }
    out
}

/// A name Excel allows for a sheet: 31 letters at most, none of `[]:*?/\`, not used yet.
fn sheet_name(name: &str, used: &mut Vec<String>) -> String {
    let base: String = name.chars().map(|c| if matches!(c, '[' | ']' | ':' | '*' | '?' | '/' | '\\') { '_' } else { c }).collect();
    let base = base.trim_matches('\'').trim();
    let base: String = if base.is_empty() { "Sheet".into() } else { base.chars().take(31).collect() };
    let mut name = base.clone();
    let mut n = 2;
    while used.iter().any(|u| u.eq_ignore_ascii_case(&name)) {
        let tail = format!(" {n}");
        name = format!("{}{tail}", base.chars().take(31 - tail.len()).collect::<String>());
        n += 1;
    }
    used.push(name.clone());
    name
}

fn write_xlsx(sheets: &[Sheet], ctx: &Ctx) -> Res<Vec<u8>> {
    use rust_xlsxwriter::{Format, Workbook};
    let bad = |_| Fail::Msg("I could not write the spreadsheet.".into());
    let fit = |s: &str| -> String { s.chars().take(32_767).collect() };
    let mut book = Workbook::new();
    let bold = Format::new().set_bold();
    let mut used = Vec::new();
    let total: usize = sheets.iter().map(|s| s.rows.len()).sum::<usize>().max(1);
    let mut done = 0usize;
    for s in sheets {
        if s.rows.len() >= XLSX_ROWS || s.head.len() > XLSX_COLS {
            return fail("That table is too big for a spreadsheet.");
        }
        let sheet = book.add_worksheet();
        sheet.set_name(sheet_name(&s.name, &mut used)).map_err(bad)?;
        for (c, name) in s.head.iter().enumerate() {
            sheet.write_string_with_format(0, c as u16, fit(name), &bold).map_err(bad)?;
        }
        for (r, row) in s.rows.iter().enumerate() {
            done += 1;
            if done % 2000 == 0 {
                ctx.tick(0.45 + 0.4 * done as f32 / total as f32, "Filling the sheet")?;
            }
            for (c, v) in row.iter().enumerate() {
                let (r, c) = (r as u32 + 1, c as u16);
                match v {
                    Value::Null => {}
                    Value::Bool(b) => {
                        sheet.write_boolean(r, c, *b).map_err(bad)?;
                    }
                    Value::Number(n) => match n.as_f64() {
                        // Whole numbers too long to keep exactly stay text.
                        Some(f) if f.abs() < 1e15 || n.is_f64() => {
                            sheet.write_number(r, c, f).map_err(bad)?;
                        }
                        _ => {
                            sheet.write_string(r, c, fit(&n.to_string())).map_err(bad)?;
                        }
                    },
                    other => {
                        sheet.write_string(r, c, fit(&text_of(other))).map_err(bad)?;
                    }
                }
            }
        }
        sheet.set_freeze_panes(1, 0).map_err(bad)?;
        sheet.autofit();
    }
    book.save_to_buffer().map_err(bad)
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{} {many}", tables::thousands(n as f64)) }
}

fn rows_note(sheets: &[Sheet]) -> String {
    let rows: usize = sheets.iter().map(|s| s.rows.len()).sum();
    if sheets.len() > 1 { format!("{}, {}", count(sheets.len(), "sheet", "sheets"), count(rows, "row", "rows")) } else { count(rows, "row", "rows") }
}

/// Tables as CSV or TSV: one file, or a folder with one file for each sheet.
fn save_delimited(input: &Path, sheets: &[Sheet], sep: char, ext: &str, ctx: &Ctx) -> Res<Outcome> {
    let dir = ctx.dir_for(input);
    let stem = naming::stem(input);
    if let [one] = sheets {
        let path = write_new(&dir, &stem, ext, write_delimited(one, sep).as_bytes())?;
        return Ok(Outcome { outputs: vec![path], note: Some(rows_note(sheets)), ..Default::default() });
    }
    let folder = Pending::dir(&dir, &stem)?;
    for (i, s) in sheets.iter().enumerate() {
        ctx.tick(0.5 + 0.4 * i as f32 / sheets.len() as f32, "Saving the sheets")?;
        write_new(folder.path(), &s.name, ext, write_delimited(s, sep).as_bytes())?;
    }
    Ok(Outcome { outputs: vec![folder.commit()?], note: Some(format!("{}, one file each", count(sheets.len(), "sheet", "sheets"))), ..Default::default() })
}

fn tree_note(v: &Value) -> String {
    match v {
        Value::Array(a) => count(a.len(), "thing", "things"),
        Value::Object(o) if o.len() == 1 => match o.values().next() {
            Some(Value::Array(a)) => count(a.len(), "thing", "things"),
            _ => "Saved".into(),
        },
        _ => "Saved".into(),
    }
}

// ---------- The entry ----------

fn read(input: &Path, kind: DataKind, ctx: &Ctx) -> Res<Data> {
    let stem = naming::stem(input);
    match kind {
        DataKind::Csv | DataKind::Tsv => read_csv(input, &stem),
        DataKind::Xlsx | DataKind::Xls | DataKind::Ods => read_workbook(input, ctx),
        DataKind::Json => read_json(input),
        DataKind::Yaml => read_yaml(input),
        DataKind::Xml => read_xml(input),
    }
}

/// The kind of the file, from its content.
pub fn kind_of(input: &Path) -> Option<DataKind> {
    use std::io::Read;
    let mut head = vec![0u8; 8192];
    let n = std::fs::File::open(input).and_then(|mut f| f.read(&mut head)).ok()?;
    sniff(input, &head[..n])
}

/// Turn a data file into another kind: `to` is one of csv, tsv, xlsx, json, yaml, xml.
pub fn convert(input: &Path, to: &str, ctx: &Ctx) -> Res<Outcome> {
    let Some(kind) = kind_of(input) else { return fail("I cannot read this as data.") };
    if !targets_for(kind).iter().any(|(v, _)| *v == to) {
        return fail("I cannot make that from this file.");
    }
    ctx.tick(0.05, "Reading")?;
    let data = read(input, kind, ctx)?;
    ctx.tick(0.4, "Changing it")?;
    let stem = naming::stem(input);
    let dir = ctx.dir_for(input);
    let save_text = |text: String, ext: &str, note: String| -> Res<Outcome> {
        ctx.tick(0.85, "Saving")?;
        let path = write_new(&dir, &stem, ext, text.as_bytes())?;
        Ok(Outcome { outputs: vec![path], note: Some(note), ..Default::default() })
    };
    match to {
        "csv" | "tsv" | "xlsx" => {
            let sheets = match data {
                Data::Tables(s) => s,
                Data::Tree(v) => tree_to_tables(&v, &stem)?,
            };
            match to {
                "csv" => save_delimited(input, &sheets, ',', "csv", ctx),
                "tsv" => save_delimited(input, &sheets, '\t', "tsv", ctx),
                _ => {
                    let bytes = write_xlsx(&sheets, ctx)?;
                    ctx.tick(0.9, "Saving")?;
                    let path = write_new(&dir, &stem, "xlsx", &bytes)?;
                    Ok(Outcome { outputs: vec![path], note: Some(rows_note(&sheets)), ..Default::default() })
                }
            }
        }
        "json" | "yaml" => {
            let (tree, note) = match &data {
                Data::Tables(s) => (tables_to_tree(s), rows_note(s)),
                Data::Tree(v) => (v.clone(), tree_note(v)),
            };
            let text = if to == "json" {
                let mut t = serde_json::to_string_pretty(&tree).map_err(|_| Fail::Msg("I could not write the JSON.".into()))?;
                t.push('\n');
                t
            } else {
                serde_yaml_ng::to_string(&tree).map_err(|_| Fail::Msg("I could not write the YAML.".into()))?
            };
            save_text(text, if to == "json" { "json" } else { "yaml" }, note)
        }
        "xml" => {
            let (tree, note) = match &data {
                Data::Tables(s) => (tables_to_xml_tree(s), rows_note(s)),
                Data::Tree(v) => (v.clone(), tree_note(v)),
            };
            save_text(to_xml(&tree), "xml", note)
        }
        _ => fail("I cannot make that from this file."),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::TempDir;
    use super::*;
    use serde_json::json;
    use std::sync::atomic::AtomicBool;

    fn run(input: &Path, to: &str) -> Res<Outcome> {
        let cancel = AtomicBool::new(false);
        let progress = |_: f32, _: &str| {};
        convert(input, to, &Ctx { cancel: &cancel, progress: &progress, out_dir: None })
    }

    fn json_of(path: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    const PEOPLE: &str = "name,age,city,code\nAda,36,London,007\nGrace,45,\"New York, NY\",12\n";

    #[test]
    fn kinds_are_told_by_content() {
        let dir = TempDir::new("data-sniff");
        let p = |n: &str| dir.path(n);
        assert_eq!(sniff(&p("t.csv"), b"a,b\n1,2\n"), Some(DataKind::Csv));
        assert_eq!(sniff(&p("t.csv"), b"a\tb\n1\t2\n"), Some(DataKind::Tsv));
        assert_eq!(sniff(&p("t.tsv"), b"a\tb\n1\t2\n"), Some(DataKind::Tsv));
        assert_eq!(sniff(&p("c.yml"), b"a: 1\n"), Some(DataKind::Yaml));
        assert_eq!(sniff(&p("x.json"), b"{\"a\":1}"), Some(DataKind::Json));
        assert_eq!(sniff(&p("data"), b" [1,2]"), Some(DataKind::Json));
        assert_eq!(sniff(&p("feed.txt"), b"<?xml version=\"1.0\"?>\n<!-- hi --><rss><a/></rss>"), Some(DataKind::Xml));
        assert_eq!(sniff(&p("a.xml"), b"<note><to>x</to></note>"), Some(DataKind::Xml));
        assert_eq!(sniff(&p("logo.xml"), b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"/>"), None);
        assert_eq!(sniff(&p("page.xml"), b"<!DOCTYPE html><html><body></body></html>"), None);
        assert_eq!(sniff(&p("page.html"), b"<html><body>hi</body></html>"), None);
        assert_eq!(sniff(&p("notes.txt"), b"just words"), None);
        assert_eq!(sniff(&p("x.bin"), b"\0\x01"), None);

        // A workbook is told by what is inside, whatever its name.
        let book = p("sheet.bin");
        let mut wb = rust_xlsxwriter::Workbook::new();
        wb.add_worksheet().write_string(0, 0, "a").unwrap();
        wb.save(&book).unwrap();
        let head = std::fs::read(&book).unwrap();
        assert_eq!(sniff(&book, &head[..64]), Some(DataKind::Xlsx));
    }

    #[test]
    fn csv_becomes_json_yaml_tsv_and_xml() {
        let dir = TempDir::new("data-csv");
        let csv = dir.path("people.csv");
        std::fs::write(&csv, PEOPLE).unwrap();

        let out = run(&csv, "json").unwrap();
        assert_eq!(out.note.as_deref(), Some("2 rows"));
        assert_eq!(json_of(&out.outputs[0]), json!([{ "name": "Ada", "age": 36, "city": "London", "code": "007" }, { "name": "Grace", "age": 45, "city": "New York, NY", "code": 12 }]));

        let yaml = run(&csv, "yaml").unwrap().outputs.remove(0);
        assert_eq!(yaml.extension().unwrap(), "yaml");
        let back: Value = serde_yaml_ng::from_str(&std::fs::read_to_string(&yaml).unwrap()).unwrap();
        assert_eq!(back[1]["city"], "New York, NY");

        let tsv = run(&csv, "tsv").unwrap().outputs.remove(0);
        assert_eq!(std::fs::read_to_string(&tsv).unwrap(), "name\tage\tcity\tcode\nAda\t36\tLondon\t007\nGrace\t45\tNew York, NY\t12\n");
        // And back from TSV to CSV.
        let again = run(&tsv, "csv").unwrap().outputs.remove(0);
        assert_eq!(std::fs::read_to_string(&again).unwrap(), PEOPLE);

        let xml = run(&csv, "xml").unwrap().outputs.remove(0);
        let text = std::fs::read_to_string(&xml).unwrap();
        assert!(text.contains("<table>") && text.contains("<row>") && text.contains("<city>New York, NY</city>"), "{text}");
        // A file never replaces another.
        assert_eq!(run(&csv, "json").unwrap().outputs[0].file_name().unwrap(), "people-1.json");
    }

    #[test]
    fn csv_to_excel_and_back() {
        let dir = TempDir::new("data-xlsx");
        let csv = dir.path("people.csv");
        std::fs::write(&csv, PEOPLE).unwrap();
        let xlsx = run(&csv, "xlsx").unwrap().outputs.remove(0);
        assert_eq!(data_kind(&xlsx), Some(DataKind::Xlsx));
        let back = run(&xlsx, "json").unwrap().outputs.remove(0);
        assert_eq!(json_of(&back), json!([{ "name": "Ada", "age": 36, "city": "London", "code": "007" }, { "name": "Grace", "age": 45, "city": "New York, NY", "code": 12 }]));
        let csv2 = run(&xlsx, "csv").unwrap().outputs.remove(0);
        assert_eq!(std::fs::read_to_string(&csv2).unwrap(), PEOPLE);
    }

    fn data_kind(p: &Path) -> Option<DataKind> {
        kind_of(p)
    }

    #[test]
    fn a_workbook_with_several_sheets() {
        use rust_xlsxwriter::Workbook;
        let dir = TempDir::new("data-book");
        let book = dir.path("year.xlsx");
        let mut wb = Workbook::new();
        let s = wb.add_worksheet();
        s.set_name("Jan").unwrap();
        s.write_string(0, 0, "item").unwrap();
        s.write_string(0, 1, "cost").unwrap();
        s.write_string(1, 0, "tea").unwrap();
        s.write_number(1, 1, 2.5).unwrap();
        let s = wb.add_worksheet();
        s.set_name("Feb").unwrap();
        s.write_string(0, 0, "item").unwrap();
        s.write_string(1, 0, "cake").unwrap();
        s.write_boolean(1, 1, true).unwrap();
        wb.add_worksheet().set_name("Empty").unwrap();
        wb.save(&book).unwrap();

        let out = run(&book, "json").unwrap();
        assert_eq!(out.note.as_deref(), Some("2 sheets, 2 rows"));
        assert_eq!(json_of(&out.outputs[0]), json!({ "Jan": [{ "item": "tea", "cost": 2.5 }], "Feb": [{ "item": "cake", "column 2": true }] }));

        // CSV holds one table: a folder with one file for each sheet.
        let folder = run(&book, "csv").unwrap().outputs.remove(0);
        assert!(folder.is_dir());
        assert_eq!(std::fs::read_to_string(folder.join("Jan.csv")).unwrap(), "item,cost\ntea,2.5\n");
        assert_eq!(std::fs::read_to_string(folder.join("Feb.csv")).unwrap(), "item,column 2\ncake,true\n");

        // JSON keyed by sheet goes back to a workbook with the same sheets.
        let json = run(&book, "json").unwrap().outputs.remove(0);
        let again = run(&json, "xlsx").unwrap();
        assert_eq!(again.note.as_deref(), Some("2 sheets, 2 rows"));
    }

    #[test]
    fn json_lists_become_tables() {
        let dir = TempDir::new("data-json");
        let src = dir.path("orders.json");
        std::fs::write(&src, r#"[{"id":1,"who":{"name":"Ada","city":"London"},"tags":["a","b"]},{"id":2,"who":{"name":"Lin"},"paid":true}]"#).unwrap();
        let csv = run(&src, "csv").unwrap().outputs.remove(0);
        assert_eq!(std::fs::read_to_string(&csv).unwrap(), "id,who.name,who.city,tags,paid\n1,Ada,London,\"[\"\"a\"\",\"\"b\"\"]\",\n2,Lin,,,true\n");
        let xlsx = run(&src, "xlsx").unwrap().outputs.remove(0);
        assert_eq!(kind_of(&xlsx), Some(DataKind::Xlsx));
        // A single number is no table.
        let one = dir.path("n.json");
        std::fs::write(&one, "42").unwrap();
        assert!(matches!(run(&one, "csv"), Err(Fail::Msg(_))));
        // Broken JSON says where.
        let broken = dir.path("b.json");
        std::fs::write(&broken, "{\n  \"a\": 1,\n}").unwrap();
        let Err(Fail::Msg(m)) = run(&broken, "yaml") else { panic!() };
        assert!(m.starts_with("This is not valid JSON. Line 3"), "{m}");
    }

    #[test]
    fn json_yaml_and_xml_trees() {
        let dir = TempDir::new("data-tree");
        let src = dir.path("cfg.json");
        let tree = json!({ "app": { "name": "Hatch & Co", "port": 8080, "debug": false, "hosts": ["a", "b"] } });
        std::fs::write(&src, tree.to_string()).unwrap();

        let yaml = run(&src, "yaml").unwrap().outputs.remove(0);
        let back = run(&yaml, "json").unwrap().outputs.remove(0);
        assert_eq!(json_of(&back), tree);

        let xml = run(&src, "xml").unwrap().outputs.remove(0);
        let text = std::fs::read_to_string(&xml).unwrap();
        assert!(text.contains("<app>") && text.contains("<name>Hatch &amp; Co</name>") && text.contains("  <hosts>a</hosts>\n  <hosts>b</hosts>"), "{text}");
        // XML gives words back as text: numbers and true or false come back as words.
        let back = json_of(&run(&xml, "json").unwrap().outputs[0]);
        assert_eq!(back, json!({ "app": { "name": "Hatch & Co", "port": "8080", "debug": "false", "hosts": ["a", "b"] } }));
    }

    #[test]
    fn xml_is_read_with_attributes_text_and_repeats() {
        let v = parse_xml("<?xml version=\"1.0\"?>\n<shop id=\"7\"><item sku=\"a1\">Tea &amp; cake</item><item sku=\"b2\"><![CDATA[<b>Jam</b>]]></item><note>Open &#65;M</note><empty/></shop>").unwrap();
        assert_eq!(
            v,
            json!({ "shop": { "@id": "7", "item": [{ "@sku": "a1", "#text": "Tea & cake" }, { "@sku": "b2", "#text": "<b>Jam</b>" }], "note": "Open AM", "empty": null } })
        );
        let xml = to_xml(&v);
        assert!(xml.contains("<shop id=\"7\">") && xml.contains("<item sku=\"a1\">Tea &amp; cake</item>") && xml.contains("<empty/>"), "{xml}");
        assert_eq!(parse_xml(&xml).unwrap(), v);
        // Repeated rows deep down make a table.
        let sheets = tree_to_tables(&v, "shop").unwrap();
        assert_eq!(sheets[0].head, ["@sku", "#text"]);
        assert_eq!(sheets[0].rows.len(), 2);
        assert!(parse_xml("<a><b></a>").is_err());
        assert!(parse_xml("").is_err());
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(element_name("first name"), "first_name");
        assert_eq!(element_name("2nd"), "_2nd");
        assert_eq!(element_name("xmlish"), "_xmlish");
        assert_eq!(element_name(""), "_");
        let v = json!([{ "a b": 1 }, { "a b": 2 }]);
        let xml = to_xml(&v);
        assert!(xml.contains("<root>\n  <item>\n    <a_b>1</a_b>"), "{xml}");
        let mut used = Vec::new();
        assert_eq!(sheet_name("Q1: sales/costs", &mut used), "Q1_ sales_costs");
        assert_eq!(sheet_name("q1_ sales_costs", &mut used), "q1_ sales_costs 2");
        assert_eq!(sheet_name(&"x".repeat(40), &mut used).len(), 31);
    }

    #[test]
    fn yaml_and_xml_to_tables() {
        let dir = TempDir::new("data-yaml");
        let src = dir.path("team.yaml");
        std::fs::write(&src, "- name: Ada\n  role: lead\n- name: Lin\n  role: dev\n").unwrap();
        let csv = run(&src, "csv").unwrap().outputs.remove(0);
        assert_eq!(std::fs::read_to_string(&csv).unwrap(), "name,role\nAda,lead\nLin,dev\n");
        let xml = run(&src, "xml").unwrap().outputs.remove(0);
        let csv2 = run(&xml, "csv").unwrap().outputs.remove(0);
        assert_eq!(std::fs::read_to_string(&csv2).unwrap(), "name,role\nAda,lead\nLin,dev\n");
        // What makes no sense is refused plainly.
        assert!(matches!(run(&src, "yaml"), Err(Fail::Msg(_))));
        let bad = dir.path("bad.yaml");
        std::fs::write(&bad, "a: [1, 2\n").unwrap();
        assert!(matches!(run(&bad, "json"), Err(Fail::Msg(m)) if m.starts_with("This is not valid YAML")));
    }

    #[test]
    fn every_kind_offers_targets_without_itself() {
        for k in [DataKind::Csv, DataKind::Tsv, DataKind::Xlsx, DataKind::Xls, DataKind::Ods, DataKind::Json, DataKind::Yaml, DataKind::Xml] {
            let t = targets_for(k);
            assert!(t.len() >= 4);
            for (v, label) in t {
                assert!(label.len() <= 12 && !v.is_empty());
            }
        }
        assert!(!targets_for(DataKind::Json).iter().any(|(v, _)| *v == "json"));
        assert!(targets_for(DataKind::Xls).iter().any(|(v, _)| *v == "xlsx"));
    }
}
