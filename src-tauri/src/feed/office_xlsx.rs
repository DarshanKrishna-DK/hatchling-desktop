//! Spreadsheets (.xlsx, .xlsm, .xls, .ods) to PDF: every visible sheet as a table across
//! pages, read with calamine.
//!
//! The table is fitted to the width of the page (turned sideways when it is wide, and the
//! letters made smaller down to a limit). Tables still too wide are cut into bands of columns,
//! one after the other. The first row is repeated at the top of every page, and the sheet's
//! name is written small above it.

// The coordinator wires these into the actions list; until then only the tests reach them.
#![cfg_attr(not(test), allow(dead_code))]

use super::naming;
use super::office::{Align, Line, Span, draw_line, pages_note, wrap, Pictures};
use super::paper::{BLACK, Face, GREY, Paper};
use super::{Ctx, Outcome, Res, fail, pdf};
use calamine::{Data, Reader, SheetType, SheetVisible};
use std::path::Path;

const MARGIN: f32 = 36.0;
const SIZE: f32 = 9.0;
const MIN_SIZE: f32 = 6.5;
const PAD: f32 = 4.0;
/// A column is never wider than this; longer words wrap inside it.
const MAX_COL: f32 = 190.0;
const MIN_COL: f32 = 22.0;
/// At most this many rows of one sheet are shown.
const MAX_ROWS: usize = 30_000;
const PORTRAIT: (f32, f32) = (595.28, 841.89);
const LANDSCAPE: (f32, f32) = (841.89, 595.28);
const LINE: [f32; 3] = [0.82, 0.83, 0.86];
const HEAD_BG: [f32; 3] = [0.93, 0.94, 0.96];

/// One cell as it is shown.
struct Cell {
    text: String,
    number: bool,
}

/// A number as a person would write it: no long tails from binary fractions.
fn number(v: f64) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    if v.fract() == 0.0 && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    let digits = 10 - (v.abs().log10().floor() as i32 + 1).clamp(-4, 10);
    let s = format!("{:.*}", digits.max(0) as usize, v);
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if s == "-0" { "0".into() } else { s }
}

fn cell_text(d: &Data) -> Cell {
    match d {
        Data::Empty => Cell { text: String::new(), number: false },
        Data::String(s) => Cell { text: s.clone(), number: false },
        Data::Int(i) => Cell { text: i.to_string(), number: true },
        Data::Float(f) => Cell { text: number(*f), number: true },
        Data::Bool(b) => Cell { text: if *b { "TRUE".into() } else { "FALSE".into() }, number: false },
        Data::DateTime(dt) => {
            if dt.is_duration() {
                let total = (dt.as_f64() * 86400.0).round() as i64;
                let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
                return Cell { text: format!("{h}:{m:02}:{s:02}"), number: true };
            }
            let (y, mo, d, h, mi, s, _) = dt.to_ymd_hms_milli();
            let has_time = h != 0 || mi != 0 || s != 0;
            let text = if dt.as_f64() < 1.0 && has_time {
                // A time of day with no date.
                if s != 0 { format!("{h:02}:{mi:02}:{s:02}") } else { format!("{h:02}:{mi:02}") }
            } else if has_time {
                format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}")
            } else {
                format!("{y:04}-{mo:02}-{d:02}")
            };
            Cell { text, number: true }
        }
        Data::DateTimeIso(s) => Cell { text: s.replace('T', " "), number: true },
        Data::DurationIso(s) => Cell { text: s.clone(), number: true },
        Data::Error(e) => Cell { text: format!("{e}"), number: false },
    }
}

/// The cells of a sheet, with empty rows and columns at the edges taken off.
fn grid(range: &calamine::Range<Data>) -> (Vec<Vec<Cell>>, bool) {
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    let mut cut = false;
    for (i, row) in range.rows().enumerate() {
        if i >= MAX_ROWS {
            cut = true;
            break;
        }
        rows.push(row.iter().map(cell_text).collect());
    }
    while rows.last().map(|r| r.iter().all(|c| c.text.trim().is_empty())).unwrap_or(false) {
        rows.pop();
    }
    let lead = rows.iter().take_while(|r| r.iter().all(|c| c.text.trim().is_empty())).count();
    rows.drain(..lead);
    let width = rows.iter().map(|r| r.iter().rposition(|c| !c.text.trim().is_empty()).map(|p| p + 1).unwrap_or(0)).max().unwrap_or(0);
    let first = rows.iter().filter_map(|r| r.iter().position(|c| !c.text.trim().is_empty())).min().unwrap_or(0);
    for r in &mut rows {
        r.truncate(width);
        if first > 0 && first <= r.len() {
            r.drain(..first);
        }
        while r.len() < width - first.min(width) {
            r.push(Cell { text: String::new(), number: false });
        }
    }
    (rows, cut)
}

struct Sheet {
    name: String,
    rows: Vec<Vec<Cell>>,
}

fn read_sheets(input: &Path, ctx: &Ctx) -> Res<(Vec<Sheet>, bool)> {
    let len = std::fs::metadata(input)?.len();
    if len > super::office::MAX_FILE {
        return fail("That file is bigger than 500 MB. That is too much for me.");
    }
    let mut book = match calamine::open_workbook_auto(input) {
        Ok(b) => b,
        Err(e) => {
            let m = e.to_string().to_lowercase();
            if m.contains("password") || m.contains("encrypt") {
                return fail(super::office::LOCKED);
            }
            return fail("I could not read this spreadsheet. It may be damaged.");
        }
    };
    let visible: Vec<String> = book.sheets_metadata().iter().filter(|s| s.typ == SheetType::WorkSheet && s.visible == SheetVisible::Visible).map(|s| s.name.clone()).collect();
    let names = if visible.is_empty() { book.sheet_names() } else { visible };
    let mut sheets = Vec::new();
    let mut cut_any = false;
    for (i, name) in names.iter().enumerate() {
        ctx.tick(0.05 + 0.25 * i as f32 / names.len().max(1) as f32, "Reading the sheets")?;
        let Ok(range) = book.worksheet_range(name) else { continue };
        let (rows, cut) = grid(&range);
        cut_any |= cut;
        if !rows.is_empty() {
            sheets.push(Sheet { name: name.clone(), rows });
        }
    }
    Ok((sheets, cut_any))
}

/// The pages of one sheet.
fn lay_sheet(paper: &mut Paper, pics: &mut Pictures, sheet: &Sheet, ctx: &Ctx, from: f32, to: f32) -> Res<()> {
    let ncols = sheet.rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    // How wide each column wants to be.
    let natural = |paper: &mut Paper, size: f32| -> Vec<f32> {
        let mut w = vec![MIN_COL; ncols];
        for (r, row) in sheet.rows.iter().enumerate().take(2000) {
            for (c, cell) in row.iter().enumerate() {
                if cell.text.is_empty() {
                    continue;
                }
                let longest = cell.text.lines().max_by_key(|l| l.len()).unwrap_or("");
                let face = if r == 0 { Face::Bold } else { Face::Regular };
                let tw = paper.text_width(longest, face, size) + 2.0 * PAD;
                w[c] = w[c].max(tw.min(MAX_COL));
            }
        }
        w
    };
    let mut size = SIZE;
    let mut widths = natural(paper, size);
    let total: f32 = widths.iter().sum();
    let (pw, ph) = if total > PORTRAIT.0 - 2.0 * MARGIN { LANDSCAPE } else { PORTRAIT };
    let room = pw - 2.0 * MARGIN;
    let total: f32 = widths.iter().sum();
    if total > room {
        size = (SIZE * room / total).max(MIN_SIZE);
        widths = natural(paper, size);
    }
    // Bands of columns that each fit across the page.
    let mut bands: Vec<(usize, usize)> = Vec::new();
    let mut start = 0;
    let mut used = 0.0;
    for (c, w) in widths.iter().enumerate() {
        if c > start && used + w > room {
            bands.push((start, c));
            start = c;
            used = 0.0;
        }
        used += w;
    }
    bands.push((start, ncols));

    let lead = SINGLE_LEAD * size;
    let title_size = 8.0;
    let nb = bands.len();
    for (b, (c0, c1)) in bands.iter().copied().enumerate() {
        let cols = &widths[c0..c1];
        // A lone band that does not fill the page is stretched a little, never squeezed.
        let band_w: f32 = cols.iter().sum();
        let stretch = if band_w < room && nb == 1 { 1.0 } else { (room / band_w).min(1.0) };
        let cols: Vec<f32> = cols.iter().map(|w| w * stretch).collect();
        let row_lines = |paper: &mut Paper, row: &[Cell], bold: bool| -> (Vec<Vec<Line>>, Vec<Vec<Span>>, f32) {
            let mut all = Vec::new();
            let mut spans_all = Vec::new();
            let mut tallest = lead;
            for (k, w) in cols.iter().enumerate() {
                let text = row.get(c0 + k).map(|c| c.text.as_str()).unwrap_or("");
                let spans = vec![Span::text(text, if bold { Face::Bold } else { Face::Regular }, size, BLACK)];
                let lines = if text.is_empty() { Vec::new() } else { wrap(paper, &spans, w - 2.0 * PAD, w - 2.0 * PAD, size) };
                tallest = tallest.max(lines.len() as f32 * lead);
                all.push(lines);
                spans_all.push(spans);
            }
            (all, spans_all, tallest + 2.0 * PAD - 2.0)
        };
        let draw_row = |paper: &mut Paper, pics: &mut Pictures, row: &[Cell], y: f32, bold: bool, lines: &[Vec<Line>], spans: &[Vec<Span>], h: f32| {
            if bold {
                paper.rect(MARGIN, y, cols.iter().sum(), h, HEAD_BG);
            }
            let mut x = MARGIN;
            for (k, w) in cols.iter().enumerate() {
                let number = row.get(c0 + k).map(|c| c.number).unwrap_or(false);
                for (i, line) in lines[k].iter().enumerate() {
                    let baseline = y + PAD - 1.0 + i as f32 * lead + size * 0.95;
                    draw_line(paper, pics, &spans[k], line, x + PAD, baseline, w - 2.0 * PAD, if number && !bold { Align::Right } else { Align::Left });
                }
                x += w;
                if k + 1 < cols.len() {
                    paper.line(x, y, x, y + h, 0.3, LINE);
                }
            }
            paper.line(MARGIN, y + h, MARGIN + cols.iter().sum::<f32>(), y + h, if bold { 0.8 } else { 0.35 }, LINE);
        };
        let header = &sheet.rows[0];
        let (h_lines, h_spans, h_h) = row_lines(paper, header, true);
        let title = if nb > 1 { format!("{}  (columns {} to {})", sheet.name, c0 + 1, c1) } else { sheet.name.clone() };
        let bottom = ph - MARGIN;
        let mut y = 0.0;
        let new_page = |paper: &mut Paper, pics: &mut Pictures, y: &mut f32| {
            paper.page_sized(pw, ph);
            paper.text(MARGIN, MARGIN, &title, Face::Bold, title_size, GREY);
            *y = MARGIN + title_size + 6.0;
            paper.line(MARGIN, *y, MARGIN + cols.iter().sum::<f32>(), *y, 0.8, LINE);
            draw_row(paper, pics, header, *y, true, &h_lines, &h_spans, h_h);
            *y += h_h;
        };
        new_page(paper, pics, &mut y);
        let n = sheet.rows.len();
        for (r, row) in sheet.rows.iter().enumerate().skip(1) {
            if r % 200 == 0 {
                let part = (b as f32 + r as f32 / n as f32) / nb as f32;
                ctx.tick(from + (to - from) * part, "Laying out the pages")?;
            }
            let (lines, spans, h) = row_lines(paper, row, false);
            if y + h > bottom {
                new_page(paper, pics, &mut y);
            }
            draw_row(paper, pics, row, y, false, &lines, &spans, h);
            y += h;
        }
    }
    Ok(())
}

const SINGLE_LEAD: f32 = 1.25;

/// A spreadsheet as a PDF: every visible sheet as a table.
pub fn xlsx_to_pdf(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    ctx.tick(0.0, "Opening the spreadsheet")?;
    let (sheets, cut) = read_sheets(input, ctx)?;
    if sheets.is_empty() {
        return fail("This spreadsheet is empty.");
    }
    let mut paper = Paper::new(PORTRAIT.0, PORTRAIT.1);
    let mut pics = Pictures::default();
    let n = sheets.len();
    for (i, sheet) in sheets.iter().enumerate() {
        let (from, to) = (0.3 + 0.55 * i as f32 / n as f32, 0.3 + 0.55 * (i + 1) as f32 / n as f32);
        lay_sheet(&mut paper, &mut pics, sheet, ctx, from, to)?;
    }
    let pages = paper.pages();
    let mut doc = paper.finish();
    ctx.tick(0.9, "Saving")?;
    let path = pdf::save(&mut doc, &ctx.dir_for(input), &naming::stem(input))?;
    let mut note = pages_note(pages);
    if cut {
        note.push_str(&format!(", first {} rows of each sheet", super::tables::thousands(MAX_ROWS as f64)));
    }
    Ok(Outcome { outputs: vec![path], note: Some(note), ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::super::Fail;
    use super::super::office::fixtures;
    use super::super::office_docx::tests::ctx_run;
    use super::super::testing::TempDir;
    use super::*;
    use rust_xlsxwriter::{ExcelDateTime, Format, Workbook};

    #[test]
    fn numbers_read_like_a_person_writes_them() {
        assert_eq!(number(3.0), "3");
        assert_eq!(number(0.1 + 0.2), "0.3");
        assert_eq!(number(-2.5), "-2.5");
        assert_eq!(number(1234567.125), "1234567.125");
        assert_eq!(number(1e20), "100000000000000000000");
    }

    #[test]
    fn every_sheet_becomes_tables_on_pages() {
        let dir = TempDir::new("xlsx-pdf");
        let p = dir.path("shop.xlsx");
        let mut book = Workbook::new();
        let date = Format::new().set_num_format("yyyy-mm-dd");
        let s = book.add_worksheet().set_name("Stock").unwrap();
        s.write(0, 0, "Item").unwrap();
        s.write(0, 1, "Count").unwrap();
        s.write(0, 2, "Since").unwrap();
        for r in 1..=150u32 {
            s.write(r, 0, format!("Thing {r}")).unwrap();
            s.write(r, 1, r as f64 * 1.5).unwrap();
            s.write_with_format(r, 2, &ExcelDateTime::from_ymd(2024, 3, 5).unwrap(), &date).unwrap();
        }
        let wide = book.add_worksheet().set_name("Wide").unwrap();
        for c in 0..40u16 {
            wide.write(0, c, format!("Column heading {c}")).unwrap();
            wide.write(1, c, c as f64).unwrap();
        }
        book.add_worksheet().set_name("Empty").unwrap();
        book.save(&p).unwrap();

        let out = ctx_run(|ctx| xlsx_to_pdf(&p, ctx)).unwrap();
        let (text, pages, _) = fixtures::read_pdf(&out.outputs[0]);
        assert!(pages >= 4, "{pages}");
        assert!(text.contains("Thing 150") && text.contains("2024-03-05") && text.contains("225"), "{text}");
        // The first row comes again at the top of each page of the long sheet.
        assert!(text.matches("Since").count() >= 3, "{text}");
        assert!(text.contains("Column heading 39") && text.contains("Wide"), "{text}");
        assert!(!text.contains("Empty"), "empty sheets are left out");
        // The narrow sheet is upright.
        let (w, h) = fixtures::page_size(&out.outputs[0]);
        assert!(h > w);
    }

    #[test]
    fn wide_sheets_turn_sideways_and_empty_books_fail() {
        let dir = TempDir::new("xlsx-wide");
        let p = dir.path("wide.xlsx");
        let mut book = Workbook::new();
        let s = book.add_worksheet();
        for c in 0..9u16 {
            s.write(0, c, format!("Heading {c}")).unwrap();
            s.write(1, c, "some words here").unwrap();
        }
        book.save(&p).unwrap();
        let out = ctx_run(|ctx| xlsx_to_pdf(&p, ctx)).unwrap();
        let (w, h) = fixtures::page_size(&out.outputs[0]);
        assert!(w > h, "{w} x {h}");

        let e = dir.path("empty.xlsx");
        let mut book = Workbook::new();
        book.add_worksheet();
        book.save(&e).unwrap();
        assert!(matches!(ctx_run(|ctx| xlsx_to_pdf(&e, ctx)), Err(Fail::Msg(m)) if m.contains("empty")));
        let bad = dir.path("bad.xlsx");
        std::fs::write(&bad, b"nope").unwrap();
        assert!(matches!(ctx_run(|ctx| xlsx_to_pdf(&bad, ctx)), Err(Fail::Msg(m)) if m.contains("could not read")));
    }
}
