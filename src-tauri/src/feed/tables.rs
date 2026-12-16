//! Tables and data: CSV to a spreadsheet or to JSON, cleaning a CSV, a quick look at its
//! columns, and JSON laid out, checked or turned into a table.
//!
//! The CSV reader is our own: it finds the separator (comma, semicolon, tab or bar), follows
//! the usual quoting rules, and reads UTF-8, UTF-16 and the old western Windows encoding.

use super::naming::{self, write_new};
use super::{Ctx, Fail, Outcome, Res, fail};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::Path;

/// Tables are held in memory: refuse the very big ones.
const MAX_TABLE_BYTES: u64 = 256 * 1024 * 1024;

// ---------- Reading ----------

/// The file as text, whatever it was saved as.
pub fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    let utf16 = |rest: &[u8], le: bool| {
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, true);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, false);
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        // Not UTF-8: read it as western Windows text, one byte a letter.
        Err(_) => bytes.iter().map(|b| *b as char).collect(),
    }
}

fn read_text(path: &Path) -> Res<String> {
    if std::fs::metadata(path)?.len() > MAX_TABLE_BYTES {
        return fail("That file is too big for me to read as a table.");
    }
    Ok(decode(&std::fs::read(path)?))
}

/// The separator the table uses: the one that splits the first lines into the same number of
/// parts, and the most of them.
pub fn find_separator(text: &str) -> char {
    let mut best = (',', 0usize);
    for cand in [',', ';', '\t', '|'] {
        let mut counts = Vec::new();
        let mut quoted = false;
        let mut n = 0;
        for c in text.chars() {
            match c {
                '"' => quoted = !quoted,
                '\n' if !quoted => {
                    counts.push(n);
                    n = 0;
                    if counts.len() >= 30 {
                        break;
                    }
                }
                c if c == cand && !quoted => n += 1,
                _ => {}
            }
        }
        if n > 0 || counts.is_empty() {
            counts.push(n);
        }
        let first = counts[0];
        if first == 0 {
            continue;
        }
        let same = counts.iter().filter(|c| **c == first).count();
        // Most lines agree, and more parts wins a tie.
        if same * 10 >= counts.len() * 8 && first > best.1 {
            best = (cand, first);
        }
    }
    best.0
}

/// Read CSV text into rows of cells.
pub fn parse_csv(text: &str, sep: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    // True when the cell being read started with a quote, or has anything in it.
    let mut touched = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    cell.push('"');
                    chars.next();
                }
                '"' => quoted = false,
                c => cell.push(c),
            }
            continue;
        }
        match c {
            '"' if cell.is_empty() => {
                quoted = true;
                touched = true;
            }
            c if c == sep => {
                row.push(std::mem::take(&mut cell));
                touched = true;
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                if touched || !cell.is_empty() || !row.is_empty() {
                    row.push(std::mem::take(&mut cell));
                    rows.push(std::mem::take(&mut row));
                } else {
                    // A blank line is a row with nothing in it.
                    rows.push(Vec::new());
                }
                touched = false;
            }
            c => cell.push(c),
        }
    }
    if touched || !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

/// Rows as CSV text with commas. Cells are quoted only when they need it.
pub fn write_csv(rows: &[Vec<String>]) -> String {
    let mut out = String::new();
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            if cell.contains([',', '"', '\n', '\r']) || cell.starts_with(' ') || cell.ends_with(' ') {
                out.push('"');
                out.push_str(&cell.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(cell);
            }
        }
        out.push('\n');
    }
    out
}

struct Table {
    head: Vec<String>,
    rows: Vec<Vec<String>>,
}

/// The table in a CSV file: names for the columns (from the first row) and the rows under it,
/// every row as wide as the widest.
fn load_table(path: &Path) -> Res<Table> {
    let text = read_text(path)?;
    let mut rows = parse_csv(&text, find_separator(&text));
    // Blank lines are not rows.
    rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
    if rows.is_empty() {
        return fail("This table is empty.");
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    for r in &mut rows {
        r.resize(width, String::new());
    }
    let mut seen = HashMap::<String, u32>::new();
    let head: Vec<String> = rows
        .remove(0)
        .into_iter()
        .enumerate()
        .map(|(i, name)| {
            let name = name.trim().to_string();
            let name = if name.is_empty() { format!("column {}", i + 1) } else { name };
            let n = seen.entry(name.clone()).or_insert(0);
            *n += 1;
            if *n == 1 { name } else { format!("{name} {n}") }
        })
        .collect();
    Ok(Table { head, rows })
}

/// What a cell holds, as far as a spreadsheet or JSON cares.
#[derive(Debug, PartialEq)]
pub enum Cell<'a> {
    Empty,
    Number(f64),
    Bool(bool),
    Text(&'a str),
}

/// Read a cell. Things that only look like numbers stay text: codes with zeros in front
/// (007), phone numbers with a plus, and numbers too long to keep exactly.
pub fn cell_of(raw: &str) -> Cell<'_> {
    let s = raw.trim();
    if s.is_empty() {
        return Cell::Empty;
    }
    if s.eq_ignore_ascii_case("true") {
        return Cell::Bool(true);
    }
    if s.eq_ignore_ascii_case("false") {
        return Cell::Bool(false);
    }
    let digits = s.strip_prefix('-').unwrap_or(s);
    let plain = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'-' | b'+')) && digits.as_bytes()[0].is_ascii_digit();
    let zero_first = digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0.");
    let whole_digits = digits.bytes().take_while(u8::is_ascii_digit).count();
    if plain && !zero_first && whole_digits <= 15 {
        if let Ok(n) = s.parse::<f64>() {
            if n.is_finite() {
                return Cell::Number(n);
            }
        }
    }
    Cell::Text(s)
}

fn json_number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9.0e15 { Value::from(n as i64) } else { serde_json::Number::from_f64(n).map(Value::Number).unwrap_or(Value::Null) }
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{} {many}", thousands(n as f64)) }
}

/// 1234567.5 as "1,234,567.5": at most two decimals, none when there is nothing after the point.
pub fn thousands(n: f64) -> String {
    let s = if n.fract() == 0.0 { format!("{n:.0}") } else { format!("{n:.2}").trim_end_matches('0').trim_end_matches('.').to_string() };
    let (sign, rest) = s.strip_prefix('-').map(|r| ("-", r)).unwrap_or(("", &s));
    let (whole, part) = rest.split_once('.').map(|(a, b)| (a, Some(b))).unwrap_or((rest, None));
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    match part {
        Some(p) => format!("{sign}{out}.{p}"),
        None => format!("{sign}{out}"),
    }
}

// ---------- CSV ----------

pub fn csv_to_json(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    let table = load_table(input)?;
    ctx.tick(0.4, "Turning rows into JSON")?;
    let list: Vec<Value> = table
        .rows
        .iter()
        .map(|row| {
            let mut one = Map::new();
            for (name, raw) in table.head.iter().zip(row) {
                one.insert(
                    name.clone(),
                    match cell_of(raw) {
                        Cell::Empty => Value::Null,
                        Cell::Number(n) => json_number(n),
                        Cell::Bool(b) => Value::Bool(b),
                        Cell::Text(t) => Value::String(t.to_string()),
                    },
                );
            }
            Value::Object(one)
        })
        .collect();
    ctx.tick(0.8, "Saving")?;
    let mut text = serde_json::to_string_pretty(&list).map_err(|_| Fail::Msg("I could not write the JSON.".into()))?;
    text.push('\n');
    let path = write_new(&ctx.dir_for(input), &naming::stem(input), "json", text.as_bytes())?;
    Ok(Outcome { outputs: vec![path], note: Some(count(list.len(), "row", "rows")), ..Default::default() })
}

pub fn csv_to_xlsx(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    use rust_xlsxwriter::{Format, Workbook};
    let table = load_table(input)?;
    if table.rows.len() >= 1_048_576 || table.head.len() > 16_384 {
        return fail("That table is too big for a spreadsheet.");
    }
    let bad = |_| Fail::Msg("I could not write the spreadsheet.".into());
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    let bold = Format::new().set_bold();
    // A cell holds at most 32,767 letters.
    let fit = |s: &str| -> String { s.chars().take(32_767).collect() };
    for (c, name) in table.head.iter().enumerate() {
        sheet.write_string_with_format(0, c as u16, fit(name), &bold).map_err(bad)?;
    }
    for (r, row) in table.rows.iter().enumerate() {
        if r % 2000 == 0 {
            ctx.tick(0.1 + 0.7 * r as f32 / table.rows.len() as f32, "Filling the sheet")?;
        }
        for (c, raw) in row.iter().enumerate() {
            let (r, c) = (r as u32 + 1, c as u16);
            match cell_of(raw) {
                Cell::Empty => {}
                Cell::Number(n) => {
                    sheet.write_number(r, c, n).map_err(bad)?;
                }
                Cell::Bool(b) => {
                    sheet.write_boolean(r, c, b).map_err(bad)?;
                }
                Cell::Text(t) => {
                    sheet.write_string(r, c, fit(t)).map_err(bad)?;
                }
            }
        }
    }
    // The names stay in view while scrolling, and columns are as wide as what is in them.
    sheet.set_freeze_panes(1, 0).map_err(bad)?;
    sheet.autofit();
    ctx.tick(0.85, "Saving")?;
    let bytes = book.save_to_buffer().map_err(bad)?;
    let path = write_new(&ctx.dir_for(input), &naming::stem(input), "xlsx", &bytes)?;
    Ok(Outcome { outputs: vec![path], note: Some(format!("{}, {}", count(table.rows.len(), "row", "rows"), count(table.head.len(), "column", "columns"))), ..Default::default() })
}

// ---------- JSON ----------

fn load_json(path: &Path) -> Res<Value> {
    let text = read_text(path)?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| {
        // The reason, without the place (we say the place ourselves).
        let why = e.to_string();
        let why = why.split(" at line ").next().unwrap_or("").trim().to_string();
        let why = if why.is_empty() { String::new() } else { format!(": {why}") };
        Fail::Msg(format!("This is not valid JSON. Line {}, column {}{why}.", e.line(), e.column()))
    })
}

pub fn json_format(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    let value = load_json(input)?;
    ctx.tick(0.6, "Laying it out")?;
    let mut text = serde_json::to_string_pretty(&value).map_err(|_| Fail::Msg("I could not write the JSON.".into()))?;
    text.push('\n');
    let lines = text.lines().count();
    let path = write_new(&ctx.dir_for(input), &format!("{}-formatted", naming::stem(input)), "json", text.as_bytes())?;
    Ok(Outcome { outputs: vec![path], note: Some(count(lines, "line", "lines")), ..Default::default() })
}

fn flatten(prefix: &str, v: &Value, out: &mut Vec<(String, String)>) {
    match v {
        Value::Object(o) if !o.is_empty() => {
            for (k, x) in o {
                flatten(&if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") }, x, out);
            }
        }
        Value::Null => out.push((prefix.to_string(), String::new())),
        Value::String(s) => out.push((prefix.to_string(), s.clone())),
        Value::Bool(_) | Value::Number(_) => out.push((prefix.to_string(), v.to_string())),
        // Lists (and empty things) go into one cell as they are written.
        other => out.push((prefix.to_string(), other.to_string())),
    }
}

/// A list of things becomes a table: one row for each, one column for each name. Things
/// inside things get names with a dot, such as address.city.
pub fn json_to_csv(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    let value = load_json(input)?;
    ctx.tick(0.4, "Making the table")?;
    let list = match value {
        Value::Array(a) => a,
        one @ Value::Object(_) => vec![one],
        _ => return fail("I need a list of things to make a table."),
    };
    if list.is_empty() {
        return fail("The list in this JSON is empty.");
    }
    let mut rows: Vec<Vec<String>>;
    if list.iter().all(Value::is_array) {
        // A list of lists is a table already.
        rows = list.iter().map(|r| r.as_array().unwrap().iter().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() })).collect()).collect();
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        rows.iter_mut().for_each(|r| r.resize(width, String::new()));
    } else {
        let mut names: Vec<String> = Vec::new();
        let mut index = HashMap::<String, usize>::new();
        let mut flat_rows = Vec::with_capacity(list.len());
        for item in &list {
            let mut flat = Vec::new();
            match item {
                Value::Object(_) => flatten("", item, &mut flat),
                other => flatten("value", other, &mut flat),
            }
            for (name, _) in &flat {
                if !index.contains_key(name) {
                    index.insert(name.clone(), names.len());
                    names.push(name.clone());
                }
            }
            flat_rows.push(flat);
        }
        rows = vec![names.clone()];
        for flat in flat_rows {
            let mut row = vec![String::new(); names.len()];
            for (name, value) in flat {
                row[index[&name]] = value;
            }
            rows.push(row);
        }
    }
    ctx.tick(0.8, "Saving")?;
    let path = write_new(&ctx.dir_for(input), &naming::stem(input), "csv", write_csv(&rows).as_bytes())?;
    Ok(Outcome { outputs: vec![path], note: Some(format!("{}, {}", count(list.len(), "row", "rows"), count(rows[0].len(), "column", "columns"))), ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    use serde_json::json;

    const PEOPLE: &str = "name,age,city,code,member\r\n Ada ,36,London,007,true\r\nGrace,45,\"New York, NY\",12,false\r\n\r\nAda,36,London,007,true\r\nLin,,\"said \"\"hi\"\"\",9,TRUE\r\n";

    #[test]
    fn csv_is_read_by_the_usual_rules() {
        let rows = parse_csv(PEOPLE, ',');
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[1], [" Ada ", "36", "London", "007", "true"]);
        assert_eq!(rows[2][2], "New York, NY");
        assert!(rows[3].is_empty(), "a blank line");
        assert_eq!(rows[5], ["Lin", "", "said \"hi\"", "9", "TRUE"]);
        // A quoted cell may hold line breaks; the last line needs no line break.
        assert_eq!(parse_csv("a,\"x\ny\"\nb,", ','), [vec!["a", "x\ny"], vec!["b", ""]]);
        assert_eq!(parse_csv("\"\"\n", ','), [vec![""]]);
        // What is written reads back the same.
        let back = parse_csv(&write_csv(&rows), ',');
        assert_eq!(back, rows);
    }

    #[test]
    fn the_separator_is_found() {
        assert_eq!(find_separator("a,b,c\n1,2,3\n"), ',');
        assert_eq!(find_separator("a;b;c\n1,5;2;3\n"), ';');
        assert_eq!(find_separator("a\tb\n1\t2\n"), '\t');
        assert_eq!(find_separator("a|b|c\n1|2|3"), '|');
        assert_eq!(find_separator("one column\nonly\n"), ',');
        assert_eq!(find_separator("name;note\n\"x;y,z,w\";ok\n"), ';');
    }

    #[test]
    fn old_encodings_are_read() {
        assert_eq!(decode(b"\xEF\xBB\xBFna\xC3\xAFve"), "naïve");
        assert_eq!(decode(b"caf\xE9"), "café");
        assert_eq!(decode(&[0xFF, 0xFE, b'h', 0, b'i', 0]), "hi");
        assert_eq!(decode(&[0xFE, 0xFF, 0, b'h', 0, b'i']), "hi");
    }

    #[test]
    fn cells_know_numbers_from_codes() {
        assert_eq!(cell_of(" 42 "), Cell::Number(42.0));
        assert_eq!(cell_of("-3.5"), Cell::Number(-3.5));
        assert_eq!(cell_of("1e3"), Cell::Number(1000.0));
        assert_eq!(cell_of("0.5"), Cell::Number(0.5));
        assert_eq!(cell_of("0"), Cell::Number(0.0));
        assert_eq!(cell_of("007"), Cell::Text("007"));
        assert_eq!(cell_of("+44 20 7946"), Cell::Text("+44 20 7946"));
        assert_eq!(cell_of("12345678901234567890"), Cell::Text("12345678901234567890"));
        assert_eq!(cell_of("2026-12-16"), Cell::Text("2026-12-16"));
        assert_eq!(cell_of("1,200"), Cell::Text("1,200"));
        assert_eq!(cell_of("True"), Cell::Bool(true));
        assert_eq!(cell_of("  "), Cell::Empty);
        assert_eq!(cell_of("inf"), Cell::Text("inf"));
        assert_eq!(thousands(1234567.5), "1,234,567.5");
        assert_eq!(thousands(-1200.0), "-1,200");
        assert_eq!(thousands(0.126), "0.13");
    }

    #[test]
    fn csv_becomes_json() {
        let dir = TempDir::new("csv-json");
        let csv = dir.path("people.csv");
        std::fs::write(&csv, PEOPLE).unwrap();
        let out = run_now("csv.json", &[csv], json!({})).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "people.json");
        assert_eq!(out.note.as_deref(), Some("4 rows"));
        let text = std::fs::read_to_string(&out.outputs[0]).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v[0], json!({ "name": "Ada", "age": 36, "city": "London", "code": "007", "member": true }));
        assert_eq!(v[1]["city"], "New York, NY");
        assert_eq!(v[3], json!({ "name": "Lin", "age": null, "city": "said \"hi\"", "code": 9, "member": true }));
        // The names keep the order of the columns.
        assert!(text.find("\"name\"").unwrap() < text.find("\"age\"").unwrap());
        assert!(text.find("\"age\"").unwrap() < text.find("\"city\"").unwrap());
    }

    #[test]
    fn csv_becomes_a_spreadsheet() {
        let dir = TempDir::new("csv-xlsx");
        let csv = dir.path("sales.csv");
        std::fs::write(&csv, "item;price;sold\nTea;2,5;10\nCoffee;3;25\n").unwrap();
        let out = run_now("csv.xlsx", &[csv], json!({})).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "sales.xlsx");
        assert_eq!(out.note.as_deref(), Some("2 rows, 3 columns"));
        // A spreadsheet is a zip of XML: look inside for the cells.
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&out.outputs[0]).unwrap()).unwrap();
        let mut read = |name: &str| {
            let mut s = String::new();
            std::io::Read::read_to_string(&mut zip.by_name(name).unwrap(), &mut s).unwrap();
            s
        };
        let sheet = read("xl/worksheets/sheet1.xml");
        let strings = read("xl/sharedStrings.xml");
        for word in ["item", "price", "sold", "Tea", "Coffee", "2,5"] {
            assert!(strings.contains(&format!(">{word}<")), "{word} in {strings}");
        }
        // Numbers are stored as numbers, and the first row is frozen.
        assert!(sheet.contains("<v>25</v>") && sheet.contains("<v>3</v>"), "{sheet}");
        assert!(sheet.contains("<pane"), "{sheet}");
        assert_eq!(crate::feed::sniff::kind_of(&out.outputs[0]), crate::feed::Kind::Sheet);
    }

    #[test]
    fn json_is_laid_out_and_checked() {
        let dir = TempDir::new("json");
        let file = dir.path("data.json");
        std::fs::write(&file, "\u{feff}{\"zebra\":1,\"apple\":[1,2,{\"deep\":null}],\"name\":\"caf\u{e9}\"}").unwrap();
        let out = run_now("json.format", &[file.clone()], json!({})).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "data-formatted.json");
        let text = std::fs::read_to_string(&out.outputs[0]).unwrap();
        // The order of the names is kept, with two spaces for each level.
        assert!(text.starts_with("{\n  \"zebra\": 1,\n  \"apple\": [\n    1,"), "{text}");
        assert!(text.contains("café") && text.ends_with("}\n"));
        assert_eq!(out.note.as_deref(), Some("11 lines"));

        let broken = dir.path("broken.json");
        std::fs::write(&broken, "{\n  \"a\": 1,\n  \"b\": ]\n}").unwrap();
        let Fail::Msg(why) = run_now("json.format", &[broken], json!({})).unwrap_err() else { panic!() };
        assert!(why.starts_with("This is not valid JSON. Line 3, column 8"), "{why}");
    }

    #[test]
    fn json_becomes_a_table() {
        let dir = TempDir::new("json-csv");
        let file = dir.path("orders.json");
        std::fs::write(&file, r#"[{"id":1,"who":{"name":"Ada","city":"London"},"tags":["a","b"]},{"id":2,"who":{"name":"Lin"},"paid":true,"note":"said \"hi\", twice"}]"#).unwrap();
        let out = run_now("json.csv", &[file], json!({})).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "orders.csv");
        assert_eq!(out.note.as_deref(), Some("2 rows, 6 columns"));
        let rows = parse_csv(&std::fs::read_to_string(&out.outputs[0]).unwrap(), ',');
        assert_eq!(rows[0], ["id", "who.name", "who.city", "tags", "paid", "note"]);
        assert_eq!(rows[1], ["1", "Ada", "London", "[\"a\",\"b\"]", "", ""]);
        assert_eq!(rows[2], ["2", "Lin", "", "", "true", "said \"hi\", twice"]);

        let lists = dir.path("grid.json");
        std::fs::write(&lists, "[[\"a\",\"b\"],[1,null,3]]").unwrap();
        let out = run_now("json.csv", &[lists], json!({})).unwrap();
        assert_eq!(std::fs::read_to_string(&out.outputs[0]).unwrap(), "a,b,\n1,,3\n");
        let plain = dir.path("n.json");
        std::fs::write(&plain, "42").unwrap();
        assert_eq!(run_now("json.csv", &[plain], json!({})).unwrap_err(), Fail::Msg("I need a list of things to make a table.".into()));
    }
}
