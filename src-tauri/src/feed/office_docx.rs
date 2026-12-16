//! Word documents (.docx): read into a simple model, then laid out as a PDF, or written as
//! text, Markdown or a web page.
//!
//! Read: paragraphs and runs (bold, italic, underline, size, colour, font), styles with their
//! `basedOn` chains, lists from numbering.xml, tables (borders, column widths, merged cells),
//! pictures (PNG, JPEG, GIF, BMP, TIFF, WebP; EMF and WMF are left out), page size and margins,
//! page breaks, simple headers and footers with page numbers, and text boxes (their words
//! follow the paragraph they belong to).

// The coordinator wires these into the actions list; until then only the tests reach them.
#![cfg_attr(not(test), allow(dead_code))]

use super::naming::{self, Pending, write_new};
use super::office::{
    Align, Line, LineRule, Node, Package, Pictures, Span, draw_line, emu, face_of, font_book, hex, on_off, pages_note, to_hex, wrap,
};
use super::paper::{Face, Paper, Rgb};
use super::{Ctx, Outcome, Res, fail, images, pdf};
use std::collections::HashMap;
use std::path::Path;

const PAGE_NUMBER: char = '\u{E000}';
const PAGE_COUNT: char = '\u{E001}';
const BLACK: Rgb = [0.0, 0.0, 0.0];

fn twips(v: f32) -> f32 {
    v / 20.0
}

// ---------- Properties ----------

#[derive(Clone, Default, Debug)]
struct RProps {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    caps: Option<bool>,
    hidden: Option<bool>,
    size: Option<f32>,
    color: Option<Option<Rgb>>,
    font: Option<String>,
    highlight: Option<Option<Rgb>>,
    /// 1 raised, -1 lowered, 0 normal.
    vert: Option<i8>,
}

macro_rules! over {
    ($self:ident, $o:ident, $($f:ident),*) => { $( if $o.$f.is_some() { $self.$f = $o.$f.clone(); } )* };
}

impl RProps {
    fn over(&mut self, o: &RProps) {
        over!(self, o, bold, italic, underline, strike, caps, hidden, size, color, font, highlight, vert);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Border {
    width: f32,
    color: Rgb,
}

#[derive(Clone, Default, Debug)]
struct PProps {
    align: Option<Align>,
    left: Option<f32>,
    right: Option<f32>,
    /// First line offset from `left`: positive indents, negative hangs.
    first: Option<f32>,
    before: Option<f32>,
    after: Option<f32>,
    line: Option<LineRule>,
    num_id: Option<String>,
    ilvl: Option<u8>,
    page_break_before: Option<bool>,
    keep_next: Option<bool>,
    shading: Option<Option<Rgb>>,
    border_top: Option<Option<Border>>,
    border_bottom: Option<Option<Border>>,
    outline: Option<u8>,
    contextual: Option<bool>,
}

impl PProps {
    fn over(&mut self, o: &PProps) {
        over!(self, o, align, left, right, first, before, after, line, num_id, ilvl, page_break_before, keep_next, shading, border_top, border_bottom, outline, contextual);
    }
}

/// Borders of a table: top, left, bottom, right, inside across, inside down.
#[derive(Clone, Default, Debug)]
struct TBorders([Option<Option<Border>>; 6]);

impl TBorders {
    fn over(&mut self, o: &TBorders) {
        for i in 0..6 {
            if o.0[i].is_some() {
                self.0[i] = o.0[i];
            }
        }
    }
    fn get(&self, i: usize) -> Option<Border> {
        self.0[i].flatten()
    }
}

fn border_of(n: &Node) -> Option<Border> {
    let val = n.attr("val").unwrap_or("single");
    if matches!(val, "nil" | "none") {
        return None;
    }
    let width = (n.attr_f("sz").unwrap_or(4.0) / 8.0).max(0.25);
    let color = n.attr("color").and_then(hex).unwrap_or(BLACK);
    Some(Border { width: if val == "double" { width * 2.5 } else { width }, color })
}

fn borders_of(n: &Node) -> TBorders {
    let mut b = TBorders::default();
    for (i, names) in [["top", "top"], ["left", "start"], ["bottom", "bottom"], ["right", "end"], ["insideH", "insideH"], ["insideV", "insideV"]].iter().enumerate() {
        if let Some(e) = n.child(names[0]).or_else(|| n.child(names[1])) {
            b.0[i] = Some(border_of(e));
        }
    }
    b
}

fn shading_of(n: &Node) -> Option<Rgb> {
    let fill = n.attr("fill")?;
    if fill == "auto" {
        return None;
    }
    hex(fill)
}

fn highlight_color(name: &str) -> Option<Rgb> {
    Some(match name {
        "yellow" => [1.0, 1.0, 0.0],
        "green" => [0.0, 1.0, 0.0],
        "cyan" => [0.0, 1.0, 1.0],
        "magenta" => [1.0, 0.0, 1.0],
        "blue" => [0.0, 0.0, 1.0],
        "red" => [1.0, 0.0, 0.0],
        "darkBlue" => [0.0, 0.0, 0.5],
        "darkCyan" => [0.0, 0.5, 0.5],
        "darkGreen" => [0.0, 0.5, 0.0],
        "darkMagenta" => [0.5, 0.0, 0.5],
        "darkRed" => [0.5, 0.0, 0.0],
        "darkYellow" => [0.5, 0.5, 0.0],
        "darkGray" => [0.5, 0.5, 0.5],
        "lightGray" => [0.75, 0.75, 0.75],
        "black" => [0.0, 0.0, 0.0],
        "white" => [1.0, 1.0, 1.0],
        _ => return None,
    })
}

#[derive(Clone, Default)]
struct ThemeFonts {
    major: Option<String>,
    minor: Option<String>,
}

fn parse_rpr(n: &Node, theme: &ThemeFonts) -> RProps {
    let mut r = RProps::default();
    for c in n.elems() {
        match c.name.as_str() {
            "b" => r.bold = Some(on_off(c)),
            "i" => r.italic = Some(on_off(c)),
            "u" => r.underline = Some(c.attr("val") != Some("none")),
            "strike" | "dstrike" => r.strike = Some(on_off(c)),
            "caps" | "smallCaps" => r.caps = Some(on_off(c)),
            "vanish" | "specVanish" => r.hidden = Some(on_off(c)),
            "sz" => r.size = c.attr_f("val").map(|v| v / 2.0),
            "color" => r.color = Some(c.attr("val").and_then(hex)),
            "highlight" => r.highlight = Some(c.attr("val").and_then(highlight_color)),
            "shd" => {
                if let Some(fill) = shading_of(c) {
                    r.highlight = Some(Some(fill));
                }
            }
            "vertAlign" => {
                r.vert = Some(match c.attr("val") {
                    Some("superscript") => 1,
                    Some("subscript") => -1,
                    _ => 0,
                })
            }
            "rFonts" => {
                let theme_font = |t: &str| if t.starts_with("major") { theme.major.clone() } else { theme.minor.clone() };
                r.font = c.attr("ascii").or(c.attr("hAnsi")).map(str::to_string).or_else(|| c.attr("asciiTheme").or(c.attr("hAnsiTheme")).and_then(theme_font));
            }
            _ => {}
        }
    }
    r
}

fn parse_ppr(n: &Node) -> PProps {
    let mut p = PProps::default();
    for c in n.elems() {
        match c.name.as_str() {
            "jc" => {
                p.align = Some(match c.attr("val").unwrap_or("left") {
                    "center" => Align::Center,
                    "right" | "end" => Align::Right,
                    "both" | "distribute" | "lowKashida" | "mediumKashida" | "highKashida" | "thaiDistribute" => Align::Justify,
                    _ => Align::Left,
                })
            }
            "ind" => {
                if let Some(v) = c.attr_f("left").or(c.attr_f("start")) {
                    p.left = Some(twips(v));
                }
                if let Some(v) = c.attr_f("right").or(c.attr_f("end")) {
                    p.right = Some(twips(v));
                }
                if let Some(v) = c.attr_f("hanging") {
                    p.first = Some(-twips(v));
                } else if let Some(v) = c.attr_f("firstLine") {
                    p.first = Some(twips(v));
                }
            }
            "spacing" => {
                if let Some(v) = c.attr_f("before") {
                    p.before = Some(twips(v));
                }
                if c.attr("beforeAutospacing").map(|v| v == "1" || v == "true").unwrap_or(false) {
                    p.before = Some(14.0);
                }
                if let Some(v) = c.attr_f("after") {
                    p.after = Some(twips(v));
                }
                if c.attr("afterAutospacing").map(|v| v == "1" || v == "true").unwrap_or(false) {
                    p.after = Some(14.0);
                }
                if let Some(v) = c.attr_f("line") {
                    p.line = Some(match c.attr("lineRule").unwrap_or("auto") {
                        "exact" => LineRule::Exact(twips(v).max(1.0)),
                        "atLeast" => LineRule::AtLeast(twips(v)),
                        _ => LineRule::Auto((v / 240.0).clamp(0.5, 5.0)),
                    });
                }
            }
            "numPr" => {
                if let Some(id) = c.val("numId") {
                    p.num_id = Some(id.to_string());
                }
                if let Some(l) = c.val("ilvl").and_then(|v| v.parse().ok()) {
                    p.ilvl = Some(l);
                }
            }
            "pageBreakBefore" => p.page_break_before = Some(on_off(c)),
            "keepNext" => p.keep_next = Some(on_off(c)),
            "contextualSpacing" => p.contextual = Some(on_off(c)),
            "outlineLvl" => p.outline = c.attr("val").and_then(|v| v.parse().ok()),
            "shd" => p.shading = Some(shading_of(c)),
            "pBdr" => {
                if let Some(t) = c.child("top") {
                    p.border_top = Some(border_of(t));
                }
                if let Some(b) = c.child("bottom") {
                    p.border_bottom = Some(border_of(b));
                }
            }
            _ => {}
        }
    }
    p
}

// ---------- Styles ----------

#[derive(Default)]
struct Style {
    based_on: Option<String>,
    name: String,
    ppr: PProps,
    rpr: RProps,
    borders: TBorders,
    /// Cell padding left and right.
    pad: Option<(Option<f32>, Option<f32>)>,
}

#[derive(Default)]
struct Styles {
    map: HashMap<String, Style>,
    default_para: Option<String>,
    default_table: Option<String>,
    doc_ppr: PProps,
    doc_rpr: RProps,
}

impl Styles {
    fn read(root: Option<Node>, theme: &ThemeFonts) -> Self {
        let mut s = Styles::default();
        let Some(root) = root else { return s };
        if let Some(d) = root.child("docDefaults") {
            if let Some(r) = d.at(&["rPrDefault", "rPr"]) {
                s.doc_rpr = parse_rpr(r, theme);
            }
            if let Some(p) = d.at(&["pPrDefault", "pPr"]) {
                s.doc_ppr = parse_ppr(p);
            }
        }
        for st in root.children("style") {
            let Some(id) = st.attr("styleId") else { continue };
            let kind = st.attr("type").unwrap_or("paragraph");
            let default = st.attr("default").map(|v| v == "1" || v == "true").unwrap_or(false);
            if default && kind == "paragraph" {
                s.default_para = Some(id.to_string());
            }
            if default && kind == "table" {
                s.default_table = Some(id.to_string());
            }
            let mut style = Style { based_on: st.val("basedOn").map(str::to_string), name: st.val("name").unwrap_or("").to_lowercase(), ..Default::default() };
            if let Some(p) = st.child("pPr") {
                style.ppr = parse_ppr(p);
            }
            if let Some(r) = st.child("rPr") {
                style.rpr = parse_rpr(r, theme);
            }
            if let Some(t) = st.child("tblPr") {
                if let Some(b) = t.child("tblBorders") {
                    style.borders = borders_of(b);
                }
                if let Some(m) = t.child("tblCellMar") {
                    let side = |a: &str, b: &str| m.child(a).or(m.child(b)).and_then(|n| n.attr_f("w")).map(twips);
                    style.pad = Some((side("left", "start"), side("right", "end")));
                }
            }
            s.map.insert(id.to_string(), style);
        }
        s
    }

    /// The styles from the root of the chain down to `id`.
    fn chain(&self, id: &str) -> Vec<&Style> {
        let mut out = Vec::new();
        let mut cur = Some(id.to_string());
        while let Some(c) = cur {
            if out.len() > 20 {
                break;
            }
            let Some(st) = self.map.get(&c) else { break };
            out.push(st);
            cur = st.based_on.clone();
        }
        out.reverse();
        out
    }

    fn props(&self, id: &str) -> (PProps, RProps) {
        let mut p = PProps::default();
        let mut r = RProps::default();
        for st in self.chain(id) {
            p.over(&st.ppr);
            r.over(&st.rpr);
        }
        (p, r)
    }

    fn table_borders(&self, id: &str) -> TBorders {
        let mut b = TBorders::default();
        for st in self.chain(id) {
            b.over(&st.borders);
        }
        b
    }

    fn table_pad(&self, id: &str) -> (Option<f32>, Option<f32>) {
        let mut out = (None, None);
        for st in self.chain(id) {
            if let Some((l, r)) = st.pad {
                if l.is_some() {
                    out.0 = l;
                }
                if r.is_some() {
                    out.1 = r;
                }
            }
        }
        out
    }

    fn heading_level(&self, id: &str, outline: Option<u8>) -> u8 {
        for st in self.chain(id).iter().rev() {
            if let Some(n) = st.name.strip_prefix("heading ") {
                if let Ok(n) = n.trim().parse::<u8>() {
                    return n.clamp(1, 6);
                }
            }
            if st.name == "title" {
                return 1;
            }
        }
        match outline {
            Some(o) if o < 9 => (o + 1).min(6),
            _ => 0,
        }
    }
}

// ---------- Numbering ----------

#[derive(Clone, Default)]
struct Level {
    fmt: String,
    text: String,
    start: i64,
    left: Option<f32>,
    first: Option<f32>,
    rpr: RProps,
}

#[derive(Default)]
struct Numbering {
    /// numId to (abstract id, start overrides by level).
    nums: HashMap<String, (String, HashMap<u8, i64>)>,
    abstracts: HashMap<String, Vec<Level>>,
    counters: HashMap<String, [i64; 9]>,
}

impl Numbering {
    fn read(root: Option<Node>, theme: &ThemeFonts) -> Self {
        let mut n = Numbering::default();
        let Some(root) = root else { return n };
        for a in root.children("abstractNum") {
            let Some(id) = a.attr("abstractNumId") else { continue };
            let mut levels = vec![Level::default(); 9];
            for l in a.children("lvl") {
                let Some(i) = l.attr("ilvl").and_then(|v| v.parse::<usize>().ok()).filter(|i| *i < 9) else { continue };
                let ppr = l.child("pPr").map(parse_ppr).unwrap_or_default();
                levels[i] = Level {
                    fmt: l.val("numFmt").unwrap_or("decimal").to_string(),
                    text: l.val("lvlText").unwrap_or("").to_string(),
                    start: l.val("start").and_then(|v| v.parse().ok()).unwrap_or(1),
                    left: ppr.left,
                    first: ppr.first,
                    rpr: l.child("rPr").map(|r| parse_rpr(r, theme)).unwrap_or_default(),
                };
            }
            n.abstracts.insert(id.to_string(), levels);
        }
        for num in root.children("num") {
            let (Some(id), Some(abs)) = (num.attr("numId"), num.val("abstractNumId")) else { continue };
            let mut starts = HashMap::new();
            for o in num.children("lvlOverride") {
                if let (Some(l), Some(s)) = (o.attr("ilvl").and_then(|v| v.parse::<u8>().ok()), o.val("startOverride").and_then(|v| v.parse::<i64>().ok())) {
                    starts.insert(l, s);
                }
            }
            n.nums.insert(id.to_string(), (abs.to_string(), starts));
        }
        n
    }

    fn level(&self, num_id: &str, ilvl: u8) -> Option<(Level, Vec<Level>)> {
        let (abs, starts) = self.nums.get(num_id)?;
        let mut levels = self.abstracts.get(abs)?.clone();
        for (l, s) in starts {
            if let Some(level) = levels.get_mut(*l as usize) {
                level.start = *s;
            }
        }
        Some((levels.get(ilvl as usize)?.clone(), levels))
    }

    /// The next marker of a list, such as "3." or a bullet, and its level.
    fn next(&mut self, num_id: &str, ilvl: u8) -> Option<(String, Level)> {
        if num_id == "0" {
            return None;
        }
        let (level, levels) = self.level(num_id, ilvl)?;
        let ilvl = (ilvl as usize).min(8);
        let counters = self.counters.entry(num_id.to_string()).or_insert_with(|| {
            let mut c = [0i64; 9];
            for (i, l) in levels.iter().enumerate() {
                c[i] = l.start - 1;
            }
            c
        });
        counters[ilvl] += 1;
        for (d, c) in counters.iter_mut().enumerate().skip(ilvl + 1) {
            *c = levels.get(d).map(|l| l.start - 1).unwrap_or(0);
        }
        let counters = *counters;
        if level.fmt == "none" {
            return Some((String::new(), level));
        }
        if level.fmt == "bullet" {
            return Some((bullet_char(&level.text, level.rpr.font.as_deref()), level));
        }
        let mut text = level.text.clone();
        for d in (0..9).rev() {
            let key = format!("%{}", d + 1);
            if text.contains(&key) {
                let fmt = levels.get(d).map(|l| l.fmt.as_str()).unwrap_or("decimal");
                text = text.replace(&key, &format_number(counters[d].max(0), if d == ilvl { &level.fmt } else { fmt }));
            }
        }
        Some((text, level))
    }
}

fn bullet_char(text: &str, font: Option<&str>) -> String {
    let c = text.chars().next().unwrap_or('\u{2022}');
    let font = font.unwrap_or("").to_lowercase();
    let mapped = match c {
        '\u{F0B7}' | '\u{F06C}' | '\u{F09F}' => '\u{2022}',
        '\u{F0A7}' | '\u{F06E}' | '\u{F0FA}' => '\u{25AA}',
        '\u{F0D8}' | '\u{F0E8}' => '\u{25BA}',
        '\u{F0FC}' => '\u{2713}',
        '\u{F076}' => '\u{2756}',
        'o' if font.contains("courier") => '\u{25E6}',
        '\u{A7}' if font.contains("wingdings") => '\u{25AA}',
        c if ('\u{F000}'..='\u{F0FF}').contains(&c) => '\u{2022}',
        c => c,
    };
    mapped.to_string()
}

fn format_number(n: i64, fmt: &str) -> String {
    match fmt {
        "lowerLetter" | "upperLetter" => {
            let mut s = String::new();
            let v = n.max(1);
            // a..z, then aa, bb: Word repeats the letter.
            let letter = ((v - 1) % 26) as u8;
            let times = ((v - 1) / 26 + 1) as usize;
            for _ in 0..times.min(5) {
                s.push((b'a' + letter) as char);
            }
            if fmt == "upperLetter" { s.to_uppercase() } else { s }
        }
        "lowerRoman" | "upperRoman" => {
            let r = roman(n);
            if fmt == "lowerRoman" { r.to_lowercase() } else { r }
        }
        "decimalZero" => format!("{n:02}"),
        _ => n.to_string(),
    }
}

fn roman(mut n: i64) -> String {
    if n <= 0 || n > 3999 {
        return n.to_string();
    }
    let table = [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")];
    let mut s = String::new();
    for (v, r) in table {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

// ---------- The model ----------

#[derive(Clone, Debug)]
enum Block {
    Para(Para),
    Table(Table),
    Break,
}

/// A picture that floats over the page instead of sitting in the line.
#[derive(Clone, Debug)]
struct Float {
    pic: usize,
    w: f32,
    h: f32,
    /// Measured from: "page", "margin" or "paragraph".
    h_from: String,
    h_off: f32,
    h_align: Option<String>,
    v_from: String,
    v_off: f32,
    v_align: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct Para {
    spans: Vec<Span>,
    align: Align,
    left: f32,
    right: f32,
    first: f32,
    before: f32,
    after: f32,
    line: LineRule,
    marker: Option<Span>,
    /// List level and whether it is numbered, for Markdown and HTML.
    list: Option<(u8, bool)>,
    heading: u8,
    shading: Option<Rgb>,
    border_top: Option<Border>,
    border_bottom: Option<Border>,
    keep_next: bool,
    page_break_before: bool,
    style: String,
    contextual: bool,
    /// Size of the paragraph mark: the height of an empty paragraph.
    mark: f32,
    floats: Vec<Float>,
}

#[derive(Clone, Debug, PartialEq)]
enum VMerge {
    No,
    Start,
    Cont,
}

#[derive(Clone, Debug)]
struct Cell {
    blocks: Vec<Block>,
    span: usize,
    vmerge: VMerge,
    shading: Option<Rgb>,
    /// Top, left, bottom, right.
    borders: [Option<Option<Border>>; 4],
    valign: u8,
    /// A cell that only fills the place of skipped grid columns.
    filler: bool,
}

#[derive(Clone, Debug)]
struct Row {
    cells: Vec<Cell>,
    height: f32,
    exact: bool,
    header: bool,
}

#[derive(Clone, Debug)]
struct Table {
    cols: Vec<f32>,
    rows: Vec<Row>,
    borders: TBorders,
    indent: f32,
    align: Align,
    pad: (f32, f32),
}

#[derive(Clone, Debug)]
struct Section {
    width: f32,
    height: f32,
    top: f32,
    bottom: f32,
    left: f32,
    right: f32,
    header: f32,
    footer: f32,
    title_page: bool,
}

impl Default for Section {
    fn default() -> Self {
        // US Letter with one inch margins, as Word starts.
        Section { width: 612.0, height: 792.0, top: 72.0, bottom: 72.0, left: 72.0, right: 72.0, header: 36.0, footer: 36.0, title_page: false }
    }
}

struct Doc {
    blocks: Vec<Block>,
    section: Section,
    header: Vec<Block>,
    header_first: Option<Vec<Block>>,
    footer: Vec<Block>,
    footer_first: Option<Vec<Block>>,
    pics: Pictures,
    family: Option<String>,
}

// ---------- Reading ----------

struct Reader<'a> {
    pkg: &'a mut Package,
    rels: super::office::Rels,
    styles: &'a Styles,
    numbering: &'a mut Numbering,
    pics: &'a mut Pictures,
    theme: &'a ThemeFonts,
}

#[derive(Default)]
struct Field {
    instr: String,
    result: bool,
    /// The result is replaced by a page number or count.
    replaced: bool,
    link: Option<String>,
}

/// What is being gathered while a paragraph is read.
#[derive(Default)]
struct Gather {
    /// Parts of the paragraph between page breaks.
    parts: Vec<Vec<Span>>,
    floats: Vec<Float>,
    extra: Vec<Block>,
    fields: Vec<Field>,
}

impl Gather {
    fn push(&mut self, span: Span) {
        if self.parts.is_empty() {
            self.parts.push(Vec::new());
        }
        let cur = self.parts.last_mut().unwrap();
        if let Some(last) = cur.last_mut() {
            if span.pic.is_none() && last.pic.is_none() && last.face == span.face && last.size == span.size && last.color == span.color && last.underline == span.underline && last.strike == span.strike && last.highlight == span.highlight && last.rise == span.rise && last.link == span.link {
                last.text.push_str(&span.text);
                return;
            }
        }
        cur.push(span);
    }
    fn page_break(&mut self) {
        if self.parts.is_empty() {
            self.parts.push(Vec::new());
        }
        self.parts.push(Vec::new());
    }
    fn showing(&self) -> bool {
        self.fields.iter().all(|f| f.result && !f.replaced)
    }
    fn link(&self) -> Option<String> {
        self.fields.iter().rev().find_map(|f| f.link.clone())
    }
}

fn field_kind(instr: &str) -> Option<char> {
    let word = instr.split_whitespace().next()?.to_uppercase();
    match word.as_str() {
        "PAGE" => Some(PAGE_NUMBER),
        "NUMPAGES" | "SECTIONPAGES" => Some(PAGE_COUNT),
        _ => None,
    }
}

fn field_link(instr: &str) -> Option<String> {
    let rest = instr.trim().strip_prefix("HYPERLINK")?;
    let start = rest.find('"')? + 1;
    let end = rest[start..].find('"')? + start;
    Some(rest[start..end].to_string())
}

impl Reader<'_> {
    fn blocks(&mut self, parent: &Node, tstyle: Option<&str>, out: &mut Vec<Block>) {
        for k in parent.elems() {
            match k.name.as_str() {
                "p" => self.para(k, tstyle, out),
                "tbl" => {
                    let t = self.table(k);
                    out.push(Block::Table(t));
                }
                "sdt" => {
                    if let Some(c) = k.child("sdtContent") {
                        self.blocks(c, tstyle, out);
                    }
                }
                "customXml" | "ins" | "moveTo" | "txbxContent" | "sdtContent" => self.blocks(k, tstyle, out),
                _ => {}
            }
        }
    }

    fn para(&mut self, p: &Node, tstyle: Option<&str>, out: &mut Vec<Block>) {
        let direct = p.child("pPr");
        let style_id = direct.and_then(|d| d.val("pStyle")).map(str::to_string).or_else(|| self.styles.default_para.clone()).unwrap_or_default();
        let mut pp = self.styles.doc_ppr.clone();
        let mut rp = self.styles.doc_rpr.clone();
        if let Some(t) = tstyle {
            let (tp, tr) = self.styles.props(t);
            pp.over(&tp);
            rp.over(&tr);
        }
        let (sp, sr) = self.styles.props(&style_id);
        pp.over(&sp);
        rp.over(&sr);
        if let Some(d) = direct {
            pp.over(&parse_ppr(d));
        }
        let heading = self.styles.heading_level(&style_id, pp.outline);

        let mut g = Gather::default();
        self.inline(p, &rp, None, &mut g);

        // The list marker.
        let mut marker = None;
        let mut list = None;
        if let Some(num_id) = pp.num_id.clone() {
            let ilvl = pp.ilvl.unwrap_or(0);
            if let Some((text, level)) = self.numbering.next(&num_id, ilvl) {
                if direct.and_then(|d| d.child("ind")).is_none() {
                    if let Some(l) = level.left {
                        pp.left = Some(l);
                    }
                    if let Some(f) = level.first {
                        pp.first = Some(f);
                    }
                }
                if !text.is_empty() {
                    let mut mr = rp.clone();
                    mr.underline = Some(false);
                    mr.over(&level.rpr);
                    if level.fmt == "bullet" {
                        mr.font = None;
                    }
                    marker = Some(self.span(text, &mr));
                }
                list = Some((ilvl, level.fmt != "bullet"));
            }
        }

        let mark = rp.size.unwrap_or(10.0);
        let base = Para {
            spans: Vec::new(),
            align: pp.align.unwrap_or_default(),
            left: pp.left.unwrap_or(0.0),
            right: pp.right.unwrap_or(0.0),
            first: pp.first.unwrap_or(0.0),
            before: pp.before.unwrap_or(0.0),
            after: pp.after.unwrap_or(0.0),
            line: pp.line.unwrap_or_default(),
            marker,
            list,
            heading,
            shading: pp.shading.flatten(),
            border_top: pp.border_top.flatten(),
            border_bottom: pp.border_bottom.flatten(),
            keep_next: pp.keep_next.unwrap_or(false),
            page_break_before: pp.page_break_before.unwrap_or(false),
            style: style_id,
            contextual: pp.contextual.unwrap_or(false),
            mark,
            floats: Vec::new(),
        };
        let parts = if g.parts.is_empty() { vec![Vec::new()] } else { std::mem::take(&mut g.parts) };
        let count = parts.len();
        for (i, spans) in parts.into_iter().enumerate() {
            if i > 0 {
                out.push(Block::Break);
                // The words after a page break are the same paragraph going on.
                if spans.iter().all(|s| s.text.trim().is_empty() && s.pic.is_none()) && i == count - 1 {
                    continue;
                }
            }
            let mut para = base.clone();
            if i > 0 {
                para.marker = None;
                para.before = 0.0;
                para.page_break_before = false;
            }
            if i + 1 < count {
                para.after = 0.0;
            }
            if i == 0 {
                para.floats = std::mem::take(&mut g.floats);
            }
            para.spans = spans;
            out.push(Block::Para(para));
        }
        out.append(&mut g.extra);
        // A section that ends here and starts the next on a new page.
        if let Some(sect) = direct.and_then(|d| d.child("sectPr")) {
            if !matches!(sect.val("type"), Some("continuous")) {
                out.push(Block::Break);
            }
        }
    }

    fn span(&self, text: impl Into<String>, r: &RProps) -> Span {
        let size = r.size.unwrap_or(10.0);
        let mut text: String = text.into();
        if r.caps == Some(true) {
            text = text.to_uppercase();
        }
        let mut s = Span::text(text, face_of(r.bold.unwrap_or(false), r.italic.unwrap_or(false), r.font.as_deref()), size, r.color.flatten().unwrap_or(BLACK));
        s.underline = r.underline.unwrap_or(false);
        s.strike = r.strike.unwrap_or(false);
        s.highlight = r.highlight.flatten();
        match r.vert {
            Some(1) => {
                s.size = size * 0.65;
                s.rise = size * 0.33;
            }
            Some(-1) => {
                s.size = size * 0.65;
                s.rise = -size * 0.14;
            }
            _ => {}
        }
        s
    }

    fn inline(&mut self, node: &Node, base: &RProps, link: Option<&str>, g: &mut Gather) {
        for k in node.elems() {
            match k.name.as_str() {
                "r" => self.run(k, base, link, g),
                "hyperlink" => {
                    let target = k.attr("id").and_then(|id| self.rels.target(id)).map(str::to_string).or_else(|| k.attr("anchor").map(|a| format!("#{a}")));
                    self.inline(k, base, target.as_deref().or(link), g);
                }
                "fldSimple" => {
                    let instr = k.attr("instr").unwrap_or("");
                    if let Some(c) = field_kind(instr) {
                        let r = k.find("rPr").map(|r| parse_rpr(r, self.theme)).map(|r| {
                            let mut b = base.clone();
                            b.over(&r);
                            b
                        });
                        let s = self.span(c.to_string(), r.as_ref().unwrap_or(base));
                        g.push(s);
                    } else {
                        let l = field_link(instr);
                        self.inline(k, base, l.as_deref().or(link), g);
                    }
                }
                "smartTag" | "customXml" | "ins" | "moveTo" | "dir" | "bdo" | "sdtContent" => self.inline(k, base, link, g),
                "sdt" => {
                    if let Some(c) = k.child("sdtContent") {
                        self.inline(c, base, link, g);
                    }
                }
                "oMath" | "oMathPara" => {
                    let text: String = k.all("t").iter().map(|t| t.text()).collect();
                    if !text.is_empty() && g.showing() {
                        let mut r = base.clone();
                        r.italic = Some(true);
                        let s = self.span(text, &r);
                        g.push(s);
                    }
                }
                _ => {}
            }
        }
    }

    fn run(&mut self, r: &Node, base: &RProps, link: Option<&str>, g: &mut Gather) {
        let mut rp = base.clone();
        if let Some(direct) = r.child("rPr") {
            if let Some(cs) = direct.val("rStyle") {
                let (_, cr) = self.styles.props(cs);
                rp.over(&cr);
            }
            rp.over(&parse_rpr(direct, self.theme));
        }
        let hidden = rp.hidden == Some(true);
        for k in r.elems() {
            match k.name.as_str() {
                "fldChar" => match k.attr("fldCharType") {
                    Some("begin") => g.fields.push(Field::default()),
                    Some("separate") => {
                        if let Some(f) = g.fields.last_mut() {
                            f.result = true;
                            f.link = field_link(&f.instr);
                            if let Some(c) = field_kind(&f.instr) {
                                f.replaced = true;
                                let outer = g.fields.len() < 2 || g.fields[..g.fields.len() - 1].iter().all(|f| f.result && !f.replaced);
                                if outer && !hidden {
                                    let s = self.span(c.to_string(), &rp);
                                    g.push(s);
                                }
                            }
                        }
                    }
                    Some("end") => {
                        if let Some(f) = g.fields.pop() {
                            // A page field with no result part.
                            if !f.result && g.showing() && !hidden {
                                if let Some(c) = field_kind(&f.instr) {
                                    let s = self.span(c.to_string(), &rp);
                                    g.push(s);
                                }
                            }
                        }
                    }
                    _ => {}
                },
                "instrText" => {
                    if let Some(f) = g.fields.last_mut() {
                        if !f.result {
                            f.instr.push_str(&k.text());
                        }
                    }
                }
                _ if hidden || !g.showing() => {}
                "t" => {
                    let text = k.text();
                    if !text.is_empty() {
                        let mut s = self.span(text, &rp);
                        s.link = link.map(str::to_string).or_else(|| g.link());
                        g.push(s);
                    }
                }
                "tab" | "ptab" => {
                    let s = self.span("\t", &rp);
                    g.push(s);
                }
                "br" => match k.attr("type") {
                    Some("page") => g.page_break(),
                    _ => {
                        let s = self.span("\n", &rp);
                        g.push(s);
                    }
                },
                "cr" => {
                    let s = self.span("\n", &rp);
                    g.push(s);
                }
                "noBreakHyphen" => {
                    let s = self.span("-", &rp);
                    g.push(s);
                }
                "sym" => {
                    let c = k.attr("char").and_then(|c| u32::from_str_radix(c, 16).ok()).and_then(char::from_u32);
                    if let Some(c) = c {
                        let c = if ('\u{F000}'..='\u{F0FF}').contains(&c) { bullet_char(&c.to_string(), k.attr("font")) } else { c.to_string() };
                        let s = self.span(c, &rp);
                        g.push(s);
                    }
                }
                "drawing" => self.drawing(k, &rp, g),
                "pict" | "object" => self.vml(k, &rp, g),
                "AlternateContent" => {
                    // Newer content first, with an older copy as the fallback.
                    if let Some(c) = k.child("Choice") {
                        let fake = Node { name: "r".into(), attrs: Vec::new(), kids: c.kids.clone() };
                        self.run(&fake, base, link, g);
                    } else if let Some(f) = k.child("Fallback") {
                        let fake = Node { name: "r".into(), attrs: Vec::new(), kids: f.kids.clone() };
                        self.run(&fake, base, link, g);
                    }
                }
                _ => {}
            }
        }
    }

    fn picture(&mut self, rid: &str) -> Option<usize> {
        let target = self.rels.target(rid)?.to_string();
        if self.rels.map.get(rid).map(|r| r.external).unwrap_or(false) {
            return None;
        }
        self.pics.load(self.pkg, &target)
    }

    fn drawing(&mut self, d: &Node, rp: &RProps, g: &mut Gather) {
        for holder in d.elems() {
            let anchor = holder.name == "anchor";
            if holder.name != "inline" && !anchor {
                continue;
            }
            let Some(ext) = holder.child("extent") else { continue };
            let (w, h) = (emu(ext.attr_f("cx").unwrap_or(0.0)), emu(ext.attr_f("cy").unwrap_or(0.0)));
            // Words in a text box follow the paragraph.
            for tb in holder.all("txbxContent") {
                let mut blocks = Vec::new();
                self.blocks(tb, None, &mut blocks);
                g.extra.extend(blocks);
            }
            let blip = holder.find("blip").and_then(|b| b.attr("embed")).map(str::to_string);
            let Some(pic) = blip.and_then(|rid| self.picture(&rid)) else { continue };
            if w <= 0.0 || h <= 0.0 {
                continue;
            }
            let floating = anchor && (holder.attr("behindDoc").map(|v| v == "1" || v == "true").unwrap_or(false) || holder.child("wrapNone").is_some());
            if floating {
                let pos = |name: &str, align_default: &str| -> (String, f32, Option<String>) {
                    let Some(p) = holder.child(name) else { return ("margin".into(), 0.0, Some(align_default.into())) };
                    let from = p.attr("relativeFrom").unwrap_or("margin").to_string();
                    let off = p.child("posOffset").map(|o| emu(o.text().trim().parse().unwrap_or(0.0))).unwrap_or(0.0);
                    let align = p.child("align").map(|a| a.text().trim().to_string());
                    (from, off, align)
                };
                let (h_from, h_off, h_align) = pos("positionH", "left");
                let (v_from, v_off, v_align) = pos("positionV", "top");
                g.floats.push(Float { pic, w, h, h_from, h_off, h_align, v_from, v_off, v_align });
            } else {
                let mut s = self.span("", rp);
                s.pic = Some((pic, w, h));
                g.push(s);
            }
        }
    }

    /// Old style drawings (VML): a picture with its size in the style, or a text box.
    fn vml(&mut self, n: &Node, rp: &RProps, g: &mut Gather) {
        for tb in n.all("txbxContent") {
            let mut blocks = Vec::new();
            self.blocks(tb, None, &mut blocks);
            g.extra.extend(blocks);
        }
        let Some(data) = n.find("imagedata") else { return };
        let Some(rid) = data.attr("id").or(data.attr("relid")).map(str::to_string) else { return };
        let Some(pic) = self.picture(&rid) else { return };
        let style = n.find("shape").and_then(|s| s.attr("style")).unwrap_or("").to_string();
        let dim = |key: &str| -> Option<f32> {
            let part = style.split(';').find(|p| p.trim().starts_with(key))?;
            let v = part.split(':').nth(1)?.trim();
            let num: f32 = v.trim_end_matches(|c: char| c.is_alphabetic()).parse().ok()?;
            Some(if v.ends_with("in") {
                num * 72.0
            } else if v.ends_with("cm") {
                num * 72.0 / 2.54
            } else if v.ends_with("mm") {
                num * 72.0 / 25.4
            } else if v.ends_with("px") {
                num * 0.75
            } else {
                num
            })
        };
        let (pw, ph) = self.pics.size(pic).unwrap_or((100, 100));
        let w = dim("width").unwrap_or(pw as f32 * 0.75);
        let h = dim("height").unwrap_or(ph as f32 * 0.75);
        let mut s = self.span("", rp);
        s.pic = Some((pic, w, h));
        g.push(s);
    }

    fn table(&mut self, t: &Node) -> Table {
        let tpr = t.child("tblPr");
        let style = tpr.and_then(|p| p.val("tblStyle")).map(str::to_string).or_else(|| self.styles.default_table.clone());
        let mut borders = style.as_deref().map(|s| self.styles.table_borders(s)).unwrap_or_default();
        if let Some(b) = tpr.and_then(|p| p.child("tblBorders")) {
            borders.over(&borders_of(b));
        }
        let (mut pl, mut pr) = style.as_deref().map(|s| self.styles.table_pad(s)).unwrap_or((None, None));
        if let Some(m) = tpr.and_then(|p| p.child("tblCellMar")) {
            let side = |a: &str, b: &str| m.child(a).or(m.child(b)).and_then(|n| n.attr_f("w")).map(twips);
            pl = side("left", "start").or(pl);
            pr = side("right", "end").or(pr);
        }
        let indent = tpr.and_then(|p| p.child("tblInd")).and_then(|i| i.attr_f("w")).map(twips).unwrap_or(0.0);
        let align = match tpr.and_then(|p| p.val("jc")) {
            Some("center") => Align::Center,
            Some("right" | "end") => Align::Right,
            _ => Align::Left,
        };
        let cols: Vec<f32> = t.child("tblGrid").map(|g| g.children("gridCol").map(|c| twips(c.attr_f("w").unwrap_or(0.0))).collect()).unwrap_or_default();

        let mut rows = Vec::new();
        let mut tr_nodes: Vec<&Node> = Vec::new();
        fn rows_of<'n>(n: &'n Node, out: &mut Vec<&'n Node>) {
            for k in n.elems() {
                match k.name.as_str() {
                    "tr" => out.push(k),
                    "sdt" | "sdtContent" | "customXml" => rows_of(k, out),
                    _ => {}
                }
            }
        }
        rows_of(t, &mut tr_nodes);
        for tr in tr_nodes {
            let trpr = tr.child("trPr");
            let height = trpr.and_then(|p| p.child("trHeight")).and_then(|h| h.attr_f("val")).map(twips).unwrap_or(0.0);
            let exact = trpr.and_then(|p| p.child("trHeight")).and_then(|h| h.attr("hRule")) == Some("exact");
            let header = trpr.and_then(|p| p.child("tblHeader")).map(on_off).unwrap_or(false);
            let mut cells = Vec::new();
            let before = trpr.and_then(|p| p.val("gridBefore")).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
            if before > 0 {
                cells.push(Cell { blocks: Vec::new(), span: before, vmerge: VMerge::No, shading: None, borders: [Some(None); 4], valign: 0, filler: true });
            }
            let mut tc_nodes: Vec<&Node> = Vec::new();
            fn cells_of<'n>(n: &'n Node, out: &mut Vec<&'n Node>) {
                for k in n.elems() {
                    match k.name.as_str() {
                        "tc" => out.push(k),
                        "sdt" | "sdtContent" | "customXml" => cells_of(k, out),
                        _ => {}
                    }
                }
            }
            cells_of(tr, &mut tc_nodes);
            for tc in tc_nodes {
                let tcpr = tc.child("tcPr");
                let span = tcpr.and_then(|p| p.val("gridSpan")).and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, 64);
                let vmerge = match tcpr.and_then(|p| p.child("vMerge")) {
                    None => VMerge::No,
                    Some(v) => {
                        if v.attr("val") == Some("restart") {
                            VMerge::Start
                        } else {
                            VMerge::Cont
                        }
                    }
                };
                let shading = tcpr.and_then(|p| p.child("shd")).and_then(shading_of);
                let mut cb: [Option<Option<Border>>; 4] = [None; 4];
                if let Some(b) = tcpr.and_then(|p| p.child("tcBorders")) {
                    let tb = borders_of(b);
                    cb = [tb.0[0], tb.0[1], tb.0[2], tb.0[3]];
                }
                let valign = match tcpr.and_then(|p| p.val("vAlign")) {
                    Some("center") => 1,
                    Some("bottom") => 2,
                    _ => 0,
                };
                let mut blocks = Vec::new();
                if vmerge != VMerge::Cont {
                    self.blocks(tc, style.as_deref(), &mut blocks);
                }
                cells.push(Cell { blocks, span, vmerge, shading, borders: cb, valign, filler: false });
            }
            rows.push(Row { cells, height, exact, header });
        }
        Table { cols, rows, borders, indent, align, pad: (pl.unwrap_or(5.4), pr.unwrap_or(5.4)) }
    }
}

fn read_section(s: &Node) -> Section {
    let mut sec = Section::default();
    if let Some(sz) = s.child("pgSz") {
        if let (Some(w), Some(h)) = (sz.attr_f("w"), sz.attr_f("h")) {
            if w > 100.0 && h > 100.0 {
                sec.width = twips(w);
                sec.height = twips(h);
            }
        }
    }
    if let Some(m) = s.child("pgMar") {
        let get = |k: &str, d: f32| m.attr_f(k).map(|v| twips(v).abs()).unwrap_or(d);
        sec.top = get("top", sec.top);
        sec.bottom = get("bottom", sec.bottom);
        sec.left = get("left", sec.left) + m.attr_f("gutter").map(twips).unwrap_or(0.0);
        sec.right = get("right", sec.right);
        sec.header = get("header", sec.header);
        sec.footer = get("footer", sec.footer);
    }
    // Margins that leave no room are not kept.
    if sec.left + sec.right > sec.width - 72.0 {
        sec.left = 36.0;
        sec.right = 36.0;
    }
    if sec.top + sec.bottom > sec.height - 72.0 {
        sec.top = 36.0;
        sec.bottom = 36.0;
    }
    sec.title_page = s.child("titlePg").map(on_off).unwrap_or(false);
    sec
}

fn read_theme(pkg: &mut Package, rels: &super::office::Rels) -> ThemeFonts {
    let mut t = ThemeFonts::default();
    let Some(part) = rels.of_kind("theme").map(str::to_string) else { return t };
    let Some(root) = pkg.xml(&part) else { return t };
    if let Some(fs) = root.find("fontScheme") {
        t.major = fs.at(&["majorFont", "latin"]).and_then(|l| l.attr("typeface")).filter(|s| !s.is_empty()).map(str::to_string);
        t.minor = fs.at(&["minorFont", "latin"]).and_then(|l| l.attr("typeface")).filter(|s| !s.is_empty()).map(str::to_string);
    }
    t
}

/// Read a Word file into the model.
fn read_doc(input: &Path, ctx: &Ctx, keep_raw: bool) -> Res<Doc> {
    let mut pkg = Package::open(input, "Word")?;
    let main = pkg_main_part(&mut pkg);
    let Some(root) = pkg.xml(&main) else {
        return fail("I could not read this Word file. It may be damaged.");
    };
    ctx.tick(0.05, "Reading the document")?;
    let rels = pkg.rels(&main);
    let theme = read_theme(&mut pkg, &rels);
    let styles_part = rels.of_kind("styles").map(str::to_string).unwrap_or_else(|| "word/styles.xml".into());
    let styles = Styles::read(pkg.xml(&styles_part), &theme);
    let numbering_part = rels.of_kind("numbering").map(str::to_string).unwrap_or_else(|| "word/numbering.xml".into());
    let mut numbering = Numbering::read(pkg.xml(&numbering_part), &theme);
    let mut pics = Pictures::default();
    pics.keep_raw = keep_raw;
    let Some(body) = root.child("body") else {
        return fail("I could not read this Word file. It may be damaged.");
    };
    let section = body.child("sectPr").map(read_section).unwrap_or_default();
    let mut blocks = Vec::new();
    {
        let mut reader = Reader { pkg: &mut pkg, rels: rels.clone(), styles: &styles, numbering: &mut numbering, pics: &mut pics, theme: &theme };
        reader.blocks(body, None, &mut blocks);
    }
    ctx.tick(0.25, "Reading the document")?;

    // Headers and footers of the last section.
    let mut parts: HashMap<String, Vec<Block>> = HashMap::new();
    if let Some(sect) = body.child("sectPr") {
        for (tag, prefix) in [("headerReference", "h"), ("footerReference", "f")] {
            for r in sect.children(tag) {
                let (Some(kind), Some(id)) = (r.attr("type"), r.attr("id")) else { continue };
                let Some(target) = rels.target(id).map(str::to_string) else { continue };
                let Some(xml) = pkg.xml(&target) else { continue };
                let part_rels = pkg.rels(&target);
                let mut out = Vec::new();
                let mut reader = Reader { pkg: &mut pkg, rels: part_rels, styles: &styles, numbering: &mut numbering, pics: &mut pics, theme: &theme };
                reader.blocks(&xml, None, &mut out);
                parts.insert(format!("{prefix}{kind}"), out);
            }
        }
    }
    let family = styles
        .default_para
        .as_deref()
        .map(|id| styles.props(id).1)
        .and_then(|r| r.font)
        .or_else(|| styles.doc_rpr.font.clone())
        .or_else(|| theme.minor.clone());
    Ok(Doc {
        blocks,
        section,
        header: parts.remove("hdefault").unwrap_or_default(),
        header_first: parts.remove("hfirst"),
        footer: parts.remove("fdefault").unwrap_or_default(),
        footer_first: parts.remove("ffirst"),
        pics,
        family,
    })
}

/// The main part named in the package's own relationships, usually "word/document.xml".
fn pkg_main_part(pkg: &mut Package) -> String {
    let rels = pkg.rels("");
    rels.map.values().find(|r| r.kind == "officeDocument").map(|r| r.target.clone()).filter(|t| pkg.has(t)).unwrap_or_else(|| "word/document.xml".into())
}

// ---------- Laying out ----------

/// A paragraph broken into lines for a width.
struct ParaBox<'a> {
    para: std::borrow::Cow<'a, Para>,
    lines: Vec<Line>,
    /// Where the first line starts and how wide it may be.
    first_x: f32,
    first_w: f32,
    text_w: f32,
}

impl ParaBox<'_> {
    fn lines_height(&self) -> f32 {
        self.lines.iter().map(|l| l.height(self.para.line)).sum::<f32>() + self.border_room()
    }
    fn border_room(&self) -> f32 {
        self.para.border_top.map(|b| b.width + 3.0).unwrap_or(0.0) + self.para.border_bottom.map(|b| b.width + 3.0).unwrap_or(0.0)
    }
    fn height(&self) -> f32 {
        self.para.before + self.lines_height() + self.para.after
    }
}

enum Item<'a> {
    Para(ParaBox<'a>),
    Table(TableBox<'a>),
    Break,
}

impl Item<'_> {
    fn height(&self) -> f32 {
        match self {
            Item::Para(p) => p.height(),
            Item::Table(t) => t.rows.iter().map(|r| r.height).sum(),
            Item::Break => 0.0,
        }
    }
}

struct CellBox<'a> {
    cell: &'a Cell,
    col: usize,
    x: f32,
    width: f32,
    items: Vec<Item<'a>>,
    content: f32,
    /// Rows this cell covers (more than one when merged down).
    down: usize,
}

struct RowBox<'a> {
    cells: Vec<CellBox<'a>>,
    height: f32,
    header: bool,
}

struct TableBox<'a> {
    table: &'a Table,
    x: f32,
    ncols: usize,
    rows: Vec<RowBox<'a>>,
}

/// Put page numbers into the words of a paragraph.
fn with_numbers(p: &Para, page: usize, total: Option<usize>) -> Option<Para> {
    if !p.spans.iter().any(|s| s.text.contains(PAGE_NUMBER) || s.text.contains(PAGE_COUNT)) {
        return None;
    }
    let mut q = p.clone();
    for s in &mut q.spans {
        s.text = s.text.replace(PAGE_NUMBER, &page.to_string()).replace(PAGE_COUNT, &total.map(|t| t.to_string()).unwrap_or_else(|| "9".into()));
    }
    Some(q)
}

struct Layout<'a> {
    paper: Paper,
    pics: &'a mut Pictures,
    page: usize,
    total: Option<usize>,
}

impl<'a> Layout<'a> {
    fn measure_para<'p>(&mut self, p: &'p Para, avail: f32) -> ParaBox<'p> {
        let para: std::borrow::Cow<'p, Para> = match with_numbers(p, self.page, self.total) {
            Some(q) => std::borrow::Cow::Owned(q),
            None => std::borrow::Cow::Borrowed(p),
        };
        let text_w = (avail - para.left - para.right).max(24.0);
        let mut first_x = (para.left + para.first).max(0.0);
        if let Some(m) = &para.marker {
            let mw = self.paper.text_width(&m.text, m.face, m.size);
            let after_marker = first_x + mw + m.size * 0.5;
            first_x = if para.first < 0.0 && after_marker <= para.left + 0.5 {
                para.left
            } else {
                // Like a tab stop after the marker.
                let step = 18.0;
                ((after_marker / step).ceil() * step).max(after_marker)
            };
        }
        let first_w = (avail - para.right - first_x).max(24.0);
        // Pictures wider than the room are made smaller.
        let mut para = para;
        if para.spans.iter().any(|s| s.pic.map(|(_, w, _)| w > text_w.min(first_w)).unwrap_or(false)) {
            let room = text_w.min(first_w);
            for s in para.to_mut().spans.iter_mut() {
                if let Some((id, w, h)) = s.pic {
                    if w > room {
                        s.pic = Some((id, room, h * room / w));
                    }
                }
            }
        }
        let lines = wrap(&mut self.paper, &para.spans, first_w, text_w, para.mark);
        ParaBox { para, lines, first_x, first_w, text_w }
    }

    fn measure_blocks<'p>(&mut self, blocks: &'p [Block], avail: f32) -> Vec<Item<'p>> {
        blocks
            .iter()
            .map(|b| match b {
                Block::Para(p) => Item::Para(self.measure_para(p, avail)),
                Block::Table(t) => Item::Table(self.measure_table(t, avail)),
                Block::Break => Item::Break,
            })
            .collect()
    }

    fn measure_table<'p>(&mut self, t: &'p Table, avail: f32) -> TableBox<'p> {
        let ncols = t.rows.iter().map(|r| r.cells.iter().map(|c| c.span).sum::<usize>()).max().unwrap_or(0).max(t.cols.len()).max(1);
        let mut cols = t.cols.clone();
        let known: f32 = cols.iter().sum();
        if cols.len() < ncols || known <= 1.0 {
            let fill = if known <= 1.0 { avail / ncols as f32 } else { (avail - known).max(36.0 * (ncols - cols.len()) as f32) / (ncols - cols.len()).max(1) as f32 };
            if known <= 1.0 {
                cols.clear();
            }
            while cols.len() < ncols {
                cols.push(fill);
            }
        }
        let room = (avail - t.indent.max(0.0)).max(48.0);
        let total: f32 = cols.iter().sum();
        if total > room {
            let k = room / total;
            cols.iter_mut().for_each(|c| *c *= k);
        }
        let total: f32 = cols.iter().sum();
        let x = match t.align {
            Align::Center => ((avail - total) / 2.0).max(0.0),
            Align::Right => (avail - total).max(0.0),
            _ => t.indent.max(-30.0),
        };
        let mut starts = vec![0.0f32; ncols + 1];
        for i in 0..ncols {
            starts[i + 1] = starts[i] + cols[i];
        }
        let mut rows: Vec<RowBox> = Vec::new();
        for row in &t.rows {
            let mut col = 0;
            let mut cells = Vec::new();
            for cell in &row.cells {
                let end = (col + cell.span).min(ncols);
                let width = starts[end] - starts[col.min(ncols)];
                let inner = (width - t.pad.0 - t.pad.1).max(8.0);
                let items = self.measure_blocks(&cell.blocks, inner);
                let content: f32 = items.iter().map(Item::height).sum::<f32>() + 2.0;
                cells.push(CellBox { cell, col, x: starts[col.min(ncols)], width, items, content, down: 1 });
                col = end;
            }
            let natural = cells.iter().filter(|c| c.cell.vmerge == VMerge::No).map(|c| c.content).fold(0.0f32, f32::max);
            let height = if row.exact && row.height > 0.0 { row.height } else { natural.max(row.height).max(6.0) };
            rows.push(RowBox { cells, height, header: row.header });
        }
        // Cells merged down: how far, and room for their words.
        for r in 0..rows.len() {
            for c in 0..rows[r].cells.len() {
                if rows[r].cells[c].cell.vmerge != VMerge::Start {
                    continue;
                }
                let col = rows[r].cells[c].col;
                let mut down = 1;
                while r + down < rows.len() && rows[r + down].cells.iter().any(|x| x.col == col && x.cell.vmerge == VMerge::Cont) {
                    down += 1;
                }
                rows[r].cells[c].down = down;
                let have: f32 = rows[r..r + down].iter().map(|x| x.height).sum();
                let need = rows[r].cells[c].content;
                if need > have {
                    rows[r + down - 1].height += need - have;
                }
            }
        }
        TableBox { table: t, x, ncols, rows }
    }

    fn draw_para_lines(&mut self, pb: &ParaBox, x: f32, mut y: f32, from: usize, to: usize) -> f32 {
        let p = &pb.para;
        let rule = p.line;
        if from == 0 {
            if let Some(b) = p.border_top {
                self.paper.line(x + p.left, y + b.width / 2.0, x + p.left + pb.text_w, y + b.width / 2.0, b.width, b.color);
                y += b.width + 3.0;
            }
        }
        for (i, line) in pb.lines.iter().enumerate().take(to).skip(from) {
            let h = line.height(rule);
            if let Some(bg) = p.shading {
                self.paper.rect(x + p.left.min(pb.first_x), y, pb.text_w.max(pb.first_w) + (p.left - p.left.min(pb.first_x)), h, bg);
            }
            let baseline = y + line.baseline(rule);
            let (lx, lw) = if i == 0 { (x + pb.first_x, pb.first_w) } else { (x + p.left, pb.text_w) };
            if i == 0 {
                if let Some(m) = &p.marker {
                    let mx = x + (p.left + p.first).max(0.0);
                    self.paper.text(mx, baseline, &m.text, m.face, m.size, m.color);
                }
            }
            draw_line(&mut self.paper, self.pics, &p.spans, line, lx, baseline, lw, p.align);
            y += h;
        }
        if to == pb.lines.len() {
            if let Some(b) = p.border_bottom {
                y += 2.0;
                self.paper.line(x + p.left, y + b.width / 2.0, x + p.left + pb.text_w, y + b.width / 2.0, b.width, b.color);
                y += b.width + 1.0;
            }
        }
        y
    }

    /// Draw measured items in a box with no page breaks (cells, headers and footers).
    fn draw_items(&mut self, items: &[Item], x: f32, mut y: f32, page_left: f32, page_top: f32) -> f32 {
        for item in items {
            match item {
                Item::Para(pb) => {
                    y += pb.para.before;
                    self.draw_floats(&pb.para, page_left, page_top, y);
                    y = self.draw_para_lines(pb, x, y, 0, pb.lines.len());
                    y += pb.para.after;
                }
                Item::Table(tb) => {
                    for r in 0..tb.rows.len() {
                        self.draw_row(tb, r, x, y, false);
                        y += tb.rows[r].height;
                    }
                }
                Item::Break => {}
            }
        }
        y
    }

    fn draw_floats(&mut self, p: &Para, margin_left: f32, margin_top: f32, para_top: f32) {
        let (pw, ph) = (self.paper.width, self.paper.height);
        for f in &p.floats {
            let (bx, bw) = match f.h_from.as_str() {
                "page" => (0.0, pw),
                _ => (margin_left, pw - 2.0 * margin_left),
            };
            let x = match f.h_align.as_deref() {
                Some("center") => bx + (bw - f.w) / 2.0,
                Some("right" | "outside") => bx + bw - f.w,
                Some(_) => bx,
                None => bx + f.h_off,
            };
            let (by, bh) = match f.v_from.as_str() {
                "page" => (0.0, ph),
                "paragraph" | "line" => (para_top, ph - para_top),
                _ => (margin_top, ph - 2.0 * margin_top),
            };
            let y = match f.v_align.as_deref() {
                Some("center") => by + (bh - f.h) / 2.0,
                Some("bottom" | "outside") => by + bh - f.h,
                Some(_) => by,
                None => by + f.v_off,
            };
            self.pics.draw(&mut self.paper, f.pic, x, y, f.w, f.h);
        }
    }

    fn draw_row(&mut self, tb: &TableBox, r: usize, x: f32, y: f32, page_top: bool) {
        let t = tb.table;
        let row = &tb.rows[r];
        let last_row = r + 1 == tb.rows.len();
        for cb in &row.cells {
            if cb.cell.filler {
                continue;
            }
            let cx = x + tb.x + cb.x;
            let h: f32 = if cb.cell.vmerge == VMerge::Start { tb.rows[r..(r + cb.down).min(tb.rows.len())].iter().map(|x| x.height).sum() } else { row.height };
            let cont = cb.cell.vmerge == VMerge::Cont;
            if let Some(bg) = cb.cell.shading {
                if !cont {
                    self.paper.rect(cx, y, cb.width, h, bg);
                }
            }
            if !cont {
                let off = match cb.cell.valign {
                    1 => ((h - cb.content) / 2.0).max(0.0),
                    2 => (h - cb.content).max(0.0),
                    _ => 0.0,
                };
                self.draw_items(&cb.items, cx + t.pad.0, y + 1.0 + off, x, y);
            }
            // Borders: the cell's own, or the table's.
            let first_col = cb.col == 0;
            let last_col = cb.col + cb.cell.span >= tb.ncols;
            let below_cont = tb.rows.get(r + 1).map(|n| n.cells.iter().any(|c| c.col == cb.col && c.cell.vmerge == VMerge::Cont)).unwrap_or(false);
            let top = if cont && !page_top { None } else { cb.cell.borders[0].unwrap_or(if r == 0 || page_top { t.borders.get(0) } else { t.borders.get(4) }) };
            let bottom = if below_cont { None } else { cb.cell.borders[2].unwrap_or(if last_row { t.borders.get(2) } else { t.borders.get(4) }) };
            let left = cb.cell.borders[1].unwrap_or(if first_col { t.borders.get(1) } else { t.borders.get(5) });
            let right = cb.cell.borders[3].unwrap_or(if last_col { t.borders.get(3) } else { t.borders.get(5) });
            let (x2, y2) = (cx + cb.width, y + row.height);
            if let Some(b) = top {
                self.paper.line(cx, y, x2, y, b.width, b.color);
            }
            if let Some(b) = bottom {
                self.paper.line(cx, y2, x2, y2, b.width, b.color);
            }
            if let Some(b) = left {
                self.paper.line(cx, y, cx, y2, b.width, b.color);
            }
            if let Some(b) = right {
                self.paper.line(x2, y, x2, y2, b.width, b.color);
            }
        }
    }
}

/// The main flow of pages.
struct Flow<'a, 'd> {
    lay: Layout<'a>,
    doc: &'d Doc,
    y: f32,
    top: f32,
    bottom: f32,
    started: bool,
    prev_after: f32,
    prev_style: String,
    prev_contextual: bool,
}

impl Flow<'_, '_> {
    fn sec(&self) -> &Section {
        &self.doc.section
    }

    fn body_width(&self) -> f32 {
        self.sec().width - self.sec().left - self.sec().right
    }

    fn new_page(&mut self) {
        self.lay.paper.page();
        self.lay.page += 1;
        self.started = true;
        let doc = self.doc;
        let s = doc.section.clone();
        let first = self.lay.page == 1 && s.title_page;
        let header = if first { doc.header_first.as_deref().unwrap_or(&[]) } else { &doc.header[..] };
        let footer = if first { doc.footer_first.as_deref().unwrap_or(&[]) } else { &doc.footer[..] };
        let width = self.body_width();
        let items = self.lay.measure_blocks(header, width);
        let hh: f32 = items.iter().map(Item::height).sum();
        self.lay.draw_items(&items, s.left, s.header, s.left, s.top);
        let items = self.lay.measure_blocks(footer, width);
        let fh: f32 = items.iter().map(Item::height).sum();
        self.lay.draw_items(&items, s.left, s.height - s.footer - fh, s.left, s.top);
        self.top = if hh > 0.0 { s.top.max(s.header + hh + 4.0) } else { s.top };
        self.bottom = if fh > 0.0 { (s.height - s.bottom).min(s.height - s.footer - fh - 4.0) } else { s.height - s.bottom };
        if self.bottom - self.top < 72.0 {
            self.top = s.top;
            self.bottom = s.height - s.bottom;
        }
        self.y = self.top;
        self.prev_after = 0.0;
    }

    fn at_top(&self) -> bool {
        self.y <= self.top + 0.5
    }

    fn room(&mut self, need: f32) {
        if !self.started || (self.y + need > self.bottom && !self.at_top()) {
            self.new_page();
        }
    }

    fn para(&mut self, pb: &ParaBox, next_height: f32) {
        let p = &pb.para;
        if !self.started || (p.page_break_before && !self.at_top()) {
            self.new_page();
        }
        let mut before = if self.at_top() { 0.0 } else { p.before };
        if p.contextual && self.prev_contextual && p.style == self.prev_style {
            before = 0.0;
            self.y -= self.prev_after;
        }
        let rule = p.line;
        // A heading stays with what follows it; short paragraphs are not split.
        let whole = pb.lines_height();
        let keep = if p.keep_next { whole + next_height.min(60.0) } else if pb.lines.len() <= 2 { whole } else { pb.lines[..2].iter().map(|l| l.height(rule)).sum() };
        if self.y + before + keep > self.bottom && !self.at_top() {
            self.new_page();
            before = 0.0;
        }
        self.y += before;
        let (left, top) = (self.sec().left, self.top);
        self.lay.draw_floats(p, left, top, self.y);
        let mut from = 0;
        while from < pb.lines.len() {
            // As many lines as fit on this page.
            let mut to = from;
            let mut h = if from == 0 { p.border_top.map(|b| b.width + 3.0).unwrap_or(0.0) } else { 0.0 };
            while to < pb.lines.len() {
                let lh = pb.lines[to].height(rule);
                if self.y + h + lh > self.bottom + 0.5 && (to > from || !self.at_top()) {
                    break;
                }
                h += lh;
                to += 1;
            }
            if to == from {
                self.new_page();
                continue;
            }
            let x = self.sec().left;
            self.y = self.lay.draw_para_lines(pb, x, self.y, from, to);
            from = to;
            if from < pb.lines.len() {
                self.new_page();
            }
        }
        self.y += p.after;
        self.prev_after = p.after;
        self.prev_style = p.style.clone();
        self.prev_contextual = p.contextual;
    }

    fn table(&mut self, tb: &TableBox) {
        let body = self.bottom - self.top;
        if !self.started {
            self.new_page();
        }
        let x = self.sec().left;
        let header_rows: Vec<usize> = (0..tb.rows.len()).take_while(|r| tb.rows[*r].header).collect();
        for r in 0..tb.rows.len() {
            let h = tb.rows[r].height;
            if h > body.max(self.bottom - self.top) {
                // A row taller than a page (a table used to lay out a page): its words go on
                // as plain paragraphs instead, so nothing is cut off.
                for cb in &tb.rows[r].cells {
                    for item in &cb.items {
                        self.item(item, 0.0);
                    }
                }
                continue;
            }
            if self.y + h > self.bottom && !self.at_top() {
                self.new_page();
                if !tb.rows[r].header {
                    for hr in &header_rows {
                        self.lay.draw_row(tb, *hr, x, self.y, true);
                        self.y += tb.rows[*hr].height;
                    }
                }
                self.lay.draw_row(tb, r, x, self.y, true);
            } else {
                self.lay.draw_row(tb, r, x, self.y, false);
            }
            self.y += h;
        }
        self.prev_after = 0.0;
        self.prev_contextual = false;
    }

    fn item(&mut self, item: &Item, next_height: f32) {
        match item {
            Item::Para(pb) => self.para(pb, next_height),
            Item::Table(tb) => {
                self.room(tb.rows.first().map(|r| r.height).unwrap_or(0.0).min(self.bottom - self.top));
                self.table(tb)
            }
            Item::Break => {
                if !self.started {
                    self.new_page();
                }
                self.new_page();
            }
        }
    }
}

/// Lay the document out. Returns the pages and the number of pages.
fn render(doc: &mut Doc, total: Option<usize>, ctx: &Ctx, from: f32, to: f32) -> Res<(lopdf::Document, usize)> {
    let mut pics = std::mem::take(&mut doc.pics);
    let result = render_with(doc, &mut pics, total, ctx, from, to);
    doc.pics = pics;
    result
}

fn render_with(doc: &Doc, pics: &mut Pictures, total: Option<usize>, ctx: &Ctx, from: f32, to: f32) -> Res<(lopdf::Document, usize)> {
    pics.new_pdf();
    let s = &doc.section;
    let paper = Paper::with_book(s.width, s.height, font_book(doc.family.as_deref()));
    let lay = Layout { paper, pics, page: 0, total };
    let mut flow = Flow { lay, doc, y: s.top, top: s.top, bottom: s.height - s.bottom, started: false, prev_after: 0.0, prev_style: String::new(), prev_contextual: false };
    let width = flow.body_width();
    let n = doc.blocks.len().max(1);
    // Measure a little ahead, so a heading can stay with what follows it.
    let mut next: Option<Item> = None;
    for i in 0..doc.blocks.len() {
        if i % 8 == 0 {
            ctx.tick(from + (to - from) * i as f32 / n as f32, "Laying out the pages")?;
        }
        let item = match next.take() {
            Some(it) => it,
            None => flow.lay.measure_blocks(&doc.blocks[i..i + 1], width).pop().unwrap(),
        };
        let keep = matches!(&item, Item::Para(p) if p.para.keep_next);
        let next_h = if keep && i + 1 < doc.blocks.len() {
            let it = flow.lay.measure_blocks(&doc.blocks[i + 1..i + 2], width).pop().unwrap();
            let h = match &it {
                Item::Para(p) => p.lines.iter().take(2).map(|l| l.height(p.para.line)).sum::<f32>() + p.para.before,
                Item::Table(t) => t.rows.first().map(|r| r.height).unwrap_or(0.0),
                Item::Break => 0.0,
            };
            next = Some(it);
            h
        } else {
            0.0
        };
        // Page numbers in the body need the page they land on.
        let item = match (&item, &doc.blocks[i]) {
            (Item::Para(_), Block::Para(p)) if with_numbers(p, 1, None).is_some() => {
                if !flow.started {
                    flow.new_page();
                }
                flow.lay.measure_para(p, width)
            }
            _ => {
                flow.item(&item, next_h);
                continue;
            }
        };
        flow.para(&item, next_h);
    }
    if !flow.started {
        flow.new_page();
    }
    let pages = flow.lay.paper.pages();
    Ok((flow.lay.paper.finish(), pages))
}

fn uses_page_count(doc: &Doc) -> bool {
    let has = |blocks: &[Block]| blocks.iter().any(|b| matches!(b, Block::Para(p) if p.spans.iter().any(|s| s.text.contains(PAGE_COUNT))));
    has(&doc.header) || has(&doc.footer) || doc.header_first.as_deref().map(has).unwrap_or(false) || doc.footer_first.as_deref().map(has).unwrap_or(false) || has(&doc.blocks)
}

/// A Word file as a PDF.
pub fn docx_to_pdf(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    ctx.tick(0.0, "Opening the document")?;
    let mut doc = read_doc(input, ctx, false)?;
    let (mut pdf_doc, pages) = if uses_page_count(&doc) {
        // Once to count the pages, then again with the count in place.
        let (_, count) = render(&mut doc, None, ctx, 0.3, 0.55)?;
        render(&mut doc, Some(count), ctx, 0.55, 0.85)?
    } else {
        render(&mut doc, None, ctx, 0.3, 0.85)?
    };
    ctx.tick(0.9, "Saving")?;
    let path = pdf::save(&mut pdf_doc, &ctx.dir_for(input), &naming::stem(input))?;
    Ok(Outcome { outputs: vec![path], note: Some(pages_note(pages)), ..Default::default() })
}

// ---------- Text, Markdown and HTML ----------

fn plain_text(spans: &[Span]) -> String {
    spans.iter().filter(|s| s.pic.is_none()).map(|s| s.text.replace(PAGE_NUMBER, "").replace(PAGE_COUNT, "")).collect()
}

fn text_of_blocks(blocks: &[Block], out: &mut String) {
    for b in blocks {
        match b {
            Block::Para(p) => {
                if p.heading > 0 && !out.is_empty() && !out.ends_with("\n\n") {
                    out.push('\n');
                }
                if let Some(m) = &p.marker {
                    out.push_str(&"    ".repeat(p.list.map(|l| l.0 as usize).unwrap_or(0)));
                    out.push_str(&m.text);
                    out.push(' ');
                }
                out.push_str(plain_text(&p.spans).trim_end());
                out.push('\n');
            }
            Block::Table(t) => {
                for row in &t.rows {
                    let cells: Vec<String> = row
                        .cells
                        .iter()
                        .filter(|c| !c.filler)
                        .map(|c| {
                            let mut s = String::new();
                            text_of_blocks(&c.blocks, &mut s);
                            s.trim().replace('\n', " ")
                        })
                        .collect();
                    out.push_str(&cells.join("\t"));
                    out.push('\n');
                }
                out.push('\n');
            }
            Block::Break => {}
        }
    }
}

/// The words of a Word file as a text file.
pub fn docx_to_text(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    ctx.tick(0.0, "Opening the document")?;
    let doc = read_doc(input, ctx, false)?;
    let mut text = String::new();
    text_of_blocks(&doc.blocks, &mut text);
    let text = text.trim_end().to_string() + "\n";
    if text.trim().is_empty() {
        return fail("I could not find any words in this document.");
    }
    ctx.tick(0.9, "Saving")?;
    let path = write_new(&ctx.dir_for(input), &naming::stem(input), "txt", text.as_bytes())?;
    let words = text.split_whitespace().count();
    Ok(Outcome { outputs: vec![path], note: Some(if words == 1 { "1 word".into() } else { format!("{words} words") }), ..Default::default() })
}

/// A heading is bold already: its words lose the bold mark.
fn plain_heading(spans: &[Span]) -> Vec<Span> {
    spans
        .iter()
        .map(|s| {
            let mut s = s.clone();
            if s.face == Face::Bold {
                s.face = Face::Regular;
            }
            s.color = BLACK;
            s
        })
        .collect()
}

fn md_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '|' | '#') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Pictures saved next to the Markdown file.
struct MdPictures {
    folder: Option<Pending>,
    saved: HashMap<usize, String>,
}

impl MdPictures {
    fn save(&mut self, pics: &Pictures, id: usize, dir: &Path, stem: &str) -> Option<String> {
        if let Some(p) = self.saved.get(&id) {
            return Some(p.clone());
        }
        if self.folder.is_none() {
            let pending = Pending::dir(dir, &format!("{stem}-pictures")).ok()?;
            self.folder = Some(pending);
        }
        let (bytes, ext) = match pics.raw(id) {
            Some((b, e)) => (b.to_vec(), e.to_string()),
            None => (pics.bytes_of_png(id)?, "png".into()),
        };
        let file = format!("picture-{}.{ext}", self.saved.len() + 1);
        std::fs::write(self.folder.as_ref()?.path().join(&file), bytes).ok()?;
        self.saved.insert(id, file.clone());
        Some(file)
    }
}

fn md_inline(spans: &[Span], pics: &Pictures, md: &mut MdPictures, dir: &Path, stem: &str, pic_refs: &mut Vec<String>) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < spans.len() {
        let s = &spans[i];
        if let Some((id, _, _)) = s.pic {
            if let Some(file) = md.save(pics, id, dir, stem) {
                pic_refs.push(file.clone());
                out.push_str(&format!("![](\u{1}{file})"));
            }
            i += 1;
            continue;
        }
        // Spans that look the same are joined, so the marks are not split up.
        let bold = s.face == Face::Bold;
        let italic = s.face == Face::Italic;
        let mono = s.face == Face::Mono;
        let mut text = String::new();
        let mut j = i;
        while j < spans.len() && spans[j].pic.is_none() && spans[j].face == s.face && spans[j].link == s.link {
            text.push_str(&spans[j].text.replace(PAGE_NUMBER, "").replace(PAGE_COUNT, ""));
            j += 1;
        }
        i = j;
        let text = text.replace('\t', " ");
        let lead = text.len() - text.trim_start().len();
        let trail = text.len() - text.trim_end().len();
        let core = text.trim();
        out.push_str(&text[..lead].replace('\n', "  \n"));
        if !core.is_empty() {
            let mut piece = if mono { format!("`{}`", core.replace('`', "'")) } else { md_escape(core).replace('\n', "  \n") };
            if bold {
                piece = format!("**{piece}**");
            } else if italic {
                piece = format!("*{piece}*");
            }
            if let Some(link) = &s.link {
                piece = format!("[{piece}]({})", link.replace(' ', "%20").replace(')', "%29"));
            }
            out.push_str(&piece);
        }
        out.push_str(&text[text.len() - trail..].replace('\n', "  \n"));
    }
    out
}

fn md_blocks(blocks: &[Block], pics: &Pictures, md: &mut MdPictures, dir: &Path, stem: &str, out: &mut String, refs: &mut Vec<String>) {
    let mut prev_list = false;
    for b in blocks {
        match b {
            Block::Para(p) => {
                let spans = if p.heading > 0 { plain_heading(&p.spans) } else { p.spans.clone() };
                let text = md_inline(&spans, pics, md, dir, stem, refs);
                let is_list = p.list.is_some();
                if text.trim().is_empty() && !is_list {
                    prev_list = false;
                    continue;
                }
                if !(is_list && prev_list) && !out.is_empty() {
                    out.push('\n');
                }
                if p.heading > 0 {
                    out.push_str(&"#".repeat(p.heading as usize));
                    out.push(' ');
                    out.push_str(text.trim());
                } else if let Some((level, numbered)) = p.list {
                    out.push_str(&"   ".repeat(level as usize));
                    out.push_str(if numbered { "1. " } else { "- " });
                    out.push_str(text.trim());
                } else {
                    out.push_str(text.trim());
                }
                out.push('\n');
                prev_list = is_list;
            }
            Block::Table(t) => {
                let ncols = t.rows.iter().map(|r| r.cells.iter().map(|c| c.span).sum::<usize>()).max().unwrap_or(0);
                if ncols == 0 {
                    continue;
                }
                if !out.is_empty() {
                    out.push('\n');
                }
                for (r, row) in t.rows.iter().enumerate() {
                    let mut cells: Vec<String> = Vec::new();
                    for c in &row.cells {
                        let mut s = String::new();
                        if !c.filler {
                            md_blocks(&c.blocks, pics, md, dir, stem, &mut s, refs);
                        }
                        cells.push(s.trim().replace("\n\n", "<br>").replace('\n', "<br>").replace('|', "\\|"));
                        for _ in 1..c.span {
                            cells.push(String::new());
                        }
                    }
                    while cells.len() < ncols {
                        cells.push(String::new());
                    }
                    out.push_str(&format!("| {} |\n", cells.join(" | ")));
                    if r == 0 {
                        out.push_str(&format!("|{}\n", " --- |".repeat(ncols)));
                    }
                }
                prev_list = false;
            }
            Block::Break => {}
        }
    }
}

/// A Word file as Markdown. Pictures are saved in a folder beside it.
pub fn docx_to_markdown(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    ctx.tick(0.0, "Opening the document")?;
    let doc = read_doc(input, ctx, true)?;
    let dir = ctx.dir_for(input);
    let stem = naming::stem(input);
    let mut md = MdPictures { folder: None, saved: HashMap::new() };
    let mut out = String::new();
    let mut refs = Vec::new();
    md_blocks(&doc.blocks, &doc.pics, &mut md, &dir, &stem, &mut out, &mut refs);
    if out.trim().is_empty() {
        return fail("I could not find any words in this document.");
    }
    ctx.tick(0.85, "Saving")?;
    let mut outputs = Vec::new();
    // The pictures folder first, so the note can point at its real name.
    let folder_name = match md.folder.take() {
        Some(p) => {
            let path = p.commit()?;
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            outputs.push(path);
            name
        }
        None => String::new(),
    };
    let out = out.replace('\u{1}', &format!("{}/", folder_name.replace(' ', "%20")));
    match write_new(&dir, &stem, "md", out.as_bytes()) {
        Ok(path) => outputs.insert(0, path),
        Err(e) => {
            if let Some(folder) = outputs.first() {
                let _ = std::fs::remove_dir_all(folder);
            }
            return Err(e);
        }
    }
    let note = if refs.is_empty() { "Markdown saved".to_string() } else { format!("Markdown saved, {} in a folder", if md.saved.len() == 1 { "1 picture".to_string() } else { format!("{} pictures", md.saved.len()) }) };
    Ok(Outcome { outputs, note: Some(note), ..Default::default() })
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn html_inline(spans: &[Span], pics: &Pictures) -> String {
    let mut out = String::new();
    for s in spans {
        if let Some((id, w, _)) = s.pic {
            let (bytes, mime) = match pics.raw(id) {
                Some((b, e)) => (b.to_vec(), match e {
                    "jpg" | "jpeg" => "image/jpeg",
                    "gif" => "image/gif",
                    "bmp" => "image/bmp",
                    "webp" => "image/webp",
                    "tif" | "tiff" => "image/tiff",
                    _ => "image/png",
                }),
                None => match pics.bytes_of_png(id) {
                    Some(b) => (b, "image/png"),
                    None => continue,
                },
            };
            out.push_str(&format!("<img src=\"data:{mime};base64,{}\" width=\"{}\" alt=\"\">", images::base64(&bytes), (w * 4.0 / 3.0).round()));
            continue;
        }
        let text = s.text.replace(PAGE_NUMBER, "").replace(PAGE_COUNT, "");
        if text.is_empty() {
            continue;
        }
        let mut piece = esc(&text).replace('\n', "<br>").replace('\t', "&emsp;");
        match s.face {
            Face::Bold => piece = format!("<strong>{piece}</strong>"),
            Face::Italic => piece = format!("<em>{piece}</em>"),
            Face::Mono => piece = format!("<code>{piece}</code>"),
            Face::Regular => {}
        }
        if s.underline && s.link.is_none() {
            piece = format!("<u>{piece}</u>");
        }
        if s.strike {
            piece = format!("<s>{piece}</s>");
        }
        if s.rise > 0.0 {
            piece = format!("<sup>{piece}</sup>");
        } else if s.rise < 0.0 {
            piece = format!("<sub>{piece}</sub>");
        }
        let mut style = String::new();
        if s.color != BLACK && s.link.is_none() {
            style.push_str(&format!("color:{};", to_hex(s.color)));
        }
        if let Some(h) = s.highlight {
            style.push_str(&format!("background:{};", to_hex(h)));
        }
        if !style.is_empty() {
            piece = format!("<span style=\"{style}\">{piece}</span>");
        }
        if let Some(link) = &s.link {
            let safe = link.starts_with("http://") || link.starts_with("https://") || link.starts_with("mailto:") || link.starts_with('#');
            if safe {
                piece = format!("<a href=\"{}\">{piece}</a>", esc(link));
            }
        }
        out.push_str(&piece);
    }
    out
}

fn html_blocks(blocks: &[Block], pics: &Pictures, out: &mut String) {
    // Open lists: (level, numbered).
    let mut lists: Vec<(u8, bool)> = Vec::new();
    let close_to = |lists: &mut Vec<(u8, bool)>, out: &mut String, level: Option<u8>| {
        while let Some((l, n)) = lists.last().copied() {
            if level.map(|lv| l > lv).unwrap_or(true) {
                out.push_str(if n { "</li></ol>\n" } else { "</li></ul>\n" });
                lists.pop();
            } else {
                break;
            }
        }
    };
    for b in blocks {
        match b {
            Block::Para(p) => {
                let inner = if p.heading > 0 { html_inline(&plain_heading(&p.spans), pics) } else { html_inline(&p.spans, pics) };
                if let Some((level, numbered)) = p.list {
                    close_to(&mut lists, out, Some(level));
                    match lists.last().copied() {
                        Some((l, n)) if l == level && n == numbered => out.push_str("</li>\n<li>"),
                        Some((l, _)) if l == level => {
                            lists.pop();
                            out.push_str(if numbered { "</li></ul>\n<ol>\n<li>" } else { "</li></ol>\n<ul>\n<li>" });
                            lists.push((level, numbered));
                        }
                        _ => {
                            out.push_str(if numbered { "\n<ol>\n<li>" } else { "\n<ul>\n<li>" });
                            lists.push((level, numbered));
                        }
                    }
                    out.push_str(&inner);
                    continue;
                }
                close_to(&mut lists, out, None);
                if inner.trim().is_empty() {
                    continue;
                }
                let style = match p.align {
                    Align::Center => " style=\"text-align:center\"",
                    Align::Right => " style=\"text-align:right\"",
                    _ => "",
                };
                if p.heading > 0 {
                    out.push_str(&format!("<h{0}{style}>{inner}</h{0}>\n", p.heading));
                } else {
                    out.push_str(&format!("<p{style}>{inner}</p>\n"));
                }
            }
            Block::Table(t) => {
                close_to(&mut lists, out, None);
                out.push_str("<table>\n");
                for (r, row) in t.rows.iter().enumerate() {
                    out.push_str("<tr>");
                    let mut col = 0;
                    for c in &row.cells {
                        let here = col;
                        col += c.span;
                        if c.vmerge == VMerge::Cont {
                            continue;
                        }
                        let mut attrs = String::new();
                        if c.span > 1 {
                            attrs.push_str(&format!(" colspan=\"{}\"", c.span));
                        }
                        if c.vmerge == VMerge::Start {
                            let mut down = 1;
                            while let Some(next) = t.rows.get(r + down) {
                                let mut nc = 0;
                                let cont = next.cells.iter().any(|x| {
                                    let at = nc;
                                    nc += x.span;
                                    at == here && x.vmerge == VMerge::Cont
                                });
                                if !cont {
                                    break;
                                }
                                down += 1;
                            }
                            if down > 1 {
                                attrs.push_str(&format!(" rowspan=\"{down}\""));
                            }
                        }
                        if let Some(bg) = c.shading {
                            attrs.push_str(&format!(" style=\"background:{}\"", to_hex(bg)));
                        }
                        let mut inner = String::new();
                        html_blocks(&c.blocks, pics, &mut inner);
                        let tag = if row.header || (r == 0 && t.rows.len() > 1) { "th" } else { "td" };
                        out.push_str(&format!("<{tag}{attrs}>{}</{tag}>", inner.trim()));
                    }
                    out.push_str("</tr>\n");
                }
                out.push_str("</table>\n");
            }
            Block::Break => {
                close_to(&mut lists, out, None);
            }
        }
    }
    close_to(&mut lists, out, None);
}

const STYLE: &str = "\
:root{color-scheme:light dark;--ink:#17171c;--line:#c9cad2;--wash:#f3f3f7;--link:#1a5cc7;--paper:#fff}\
@media (prefers-color-scheme:dark){:root{--ink:#ececf1;--line:#45464d;--wash:#222329;--link:#8ab4ff;--paper:#17171c}}\
*{box-sizing:border-box}\
body{margin:0;background:var(--paper);color:var(--ink);font:16px/1.6 'Segoe UI',system-ui,-apple-system,Helvetica,Arial,sans-serif}\
main{max-width:48rem;margin:0 auto;padding:3rem 1.5rem 5rem}\
h1,h2,h3,h4,h5,h6{line-height:1.25;margin:1.8em 0 .5em}h1{font-size:2em;margin-top:0}\
a{color:var(--link)}img{max-width:100%;height:auto}\
code{font-family:Consolas,'SF Mono',Menlo,monospace;font-size:.9em}\
table{border-collapse:collapse;margin:1.2em 0}th,td{border:1px solid var(--line);padding:.4em .7em;text-align:left;vertical-align:top}th{background:var(--wash)}\
td p,th p{margin:0}li{margin:.2em 0}\
@media print{main{padding:0;max-width:none}}";

/// A Word file as one web page that needs nothing else.
pub fn docx_to_html(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    ctx.tick(0.0, "Opening the document")?;
    let doc = read_doc(input, ctx, true)?;
    let mut body = String::new();
    html_blocks(&doc.blocks, &doc.pics, &mut body);
    if body.trim().is_empty() {
        return fail("I could not find any words in this document.");
    }
    let title = doc
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::Para(p) if p.heading > 0 => Some(plain_text(&p.spans).trim().to_string()).filter(|t| !t.is_empty()),
            _ => None,
        })
        .unwrap_or_else(|| naming::stem(input));
    let html = format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src data:; style-src 'unsafe-inline'\">\n<title>{}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n<main>\n{body}</main>\n</body>\n</html>\n",
        esc(&title)
    );
    ctx.tick(0.9, "Saving")?;
    let path = write_new(&ctx.dir_for(input), &naming::stem(input), "html", html.as_bytes())?;
    Ok(Outcome { outputs: vec![path], note: Some("Web page saved".into()), ..Default::default() })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::Fail;
    use super::super::office::fixtures;
    use super::super::testing::TempDir;
    use super::*;
    use std::sync::atomic::AtomicBool;

    pub fn ctx_run<T>(f: impl FnOnce(&Ctx) -> T) -> T {
        let cancel = AtomicBool::new(false);
        let progress = |_: f32, _: &str| {};
        f(&Ctx { cancel: &cancel, progress: &progress, out_dir: None })
    }

    const NS: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"";

    const STYLES: &str = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/><w:spacing w:before="240"/></w:pPr><w:rPr><w:b/><w:color w:val="2F5496"/><w:sz w:val="32"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Heading1"/><w:rPr><w:sz w:val="26"/></w:rPr></w:style>
<w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4" w:color="auto"/><w:left w:val="single" w:sz="4"/><w:bottom w:val="single" w:sz="4"/><w:right w:val="single" w:sz="4"/><w:insideH w:val="single" w:sz="4"/><w:insideV w:val="single" w:sz="4"/></w:tblBorders></w:tblPr></w:style>
</w:styles>"#;

    const NUMBERING: &str = r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val=""/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr><w:rPr><w:rFonts w:ascii="Symbol"/></w:rPr></w:lvl></w:abstractNum>
<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl><w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%2)"/><w:pPr><w:ind w:left="1440" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>
<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>
</w:numbering>"#;

    const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/><Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/><Override PartName=\"/word/header1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml\"/><Override PartName=\"/word/footer1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml\"/></Types>";

    pub fn para(text: &str) -> String {
        format!("<w:p><w:r><w:t xml:space=\"preserve\">{text}</w:t></w:r></w:p>")
    }

    /// A Word file with this body, and the parts a real one has.
    pub fn make_docx(path: &Path, body: &str, extra: &[(&str, &[u8])], rels: &str) {
        let doc = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><w:document {NS}><w:body>{body}<w:sectPr><w:headerReference w:type=\"default\" r:id=\"rIdH\"/><w:footerReference w:type=\"default\" r:id=\"rIdF\"/><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"708\" w:footer=\"708\"/></w:sectPr></w:body></w:document>");
        let doc_rels = format!(
            "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rIdS\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/><Relationship Id=\"rIdN\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering\" Target=\"numbering.xml\"/><Relationship Id=\"rIdH\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/header\" Target=\"header1.xml\"/><Relationship Id=\"rIdF\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer\" Target=\"footer1.xml\"/><Relationship Id=\"rIdL\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"https://example.com/\" TargetMode=\"External\"/>{rels}</Relationships>"
        );
        let header = format!("<w:hdr {NS}><w:p><w:r><w:t>Hatchling report</w:t></w:r></w:p></w:hdr>");
        let footer = format!("<w:ftr {NS}><w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr><w:r><w:t xml:space=\"preserve\">Page </w:t></w:r><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r><w:r><w:t xml:space=\"preserve\"> of </w:t></w:r><w:fldSimple w:instr=\" NUMPAGES \"><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p></w:ftr>");
        let mut parts: Vec<(&str, &[u8])> = vec![
            ("[Content_Types].xml", CONTENT_TYPES.as_bytes()),
            ("_rels/.rels", b"<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>"),
            ("word/document.xml", doc.as_bytes()),
            ("word/_rels/document.xml.rels", doc_rels.as_bytes()),
            ("word/styles.xml", STYLES.as_bytes()),
            ("word/numbering.xml", NUMBERING.as_bytes()),
            ("word/header1.xml", header.as_bytes()),
            ("word/footer1.xml", footer.as_bytes()),
        ];
        parts.extend_from_slice(extra);
        fixtures::zip(path, &parts);
    }

    fn rich_body() -> String {
        let pic = "<w:p><w:r><w:drawing><wp:inline><wp:extent cx=\"1270000\" cy=\"635000\"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed=\"rIdP\"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>";
        let table = "<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"3000\"/><w:gridCol w:w=\"3000\"/><w:gridCol w:w=\"3000\"/></w:tblGrid>\
<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:t>Fruit</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr><w:p><w:r><w:t>Price and stock</w:t></w:r></w:p></w:tc></w:tr>\
<w:tr><w:tc><w:tcPr><w:vMerge w:val=\"restart\"/><w:shd w:fill=\"FFF2CC\"/></w:tcPr><w:p><w:r><w:t>Apple</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>1.20</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>40</w:t></w:r></w:p></w:tc></w:tr>\
<w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc><w:tc><w:p><w:r><w:t>1.10</w:t></w:r></w:p></w:tc><w:tc><w:tbl><w:tblGrid><w:gridCol w:w=\"1000\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>Nested</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/></w:tc></w:tr></w:tbl>";
        format!(
            "<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>Garden notes</w:t></w:r></w:p>\
<w:p><w:r><w:t xml:space=\"preserve\">Plain words, </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>bold words</w:t></w:r><w:r><w:t xml:space=\"preserve\"> and </w:t></w:r><w:r><w:rPr><w:i/><w:color w:val=\"C00000\"/><w:u w:val=\"single\"/></w:rPr><w:t>red italic</w:t></w:r><w:r><w:t xml:space=\"preserve\"> with a </w:t></w:r><w:hyperlink r:id=\"rIdL\"><w:r><w:t>link</w:t></w:r></w:hyperlink><w:r><w:t>.</w:t></w:r></w:p>\
<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr><w:r><w:t>Tomatoes</w:t></w:r></w:p>\
<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr><w:r><w:t>Beans</w:t></w:r></w:p>\
<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"2\"/></w:numPr></w:pPr><w:r><w:t>Dig</w:t></w:r></w:p>\
<w:p><w:pPr><w:numPr><w:ilvl w:val=\"1\"/><w:numId w:val=\"2\"/></w:numPr></w:pPr><w:r><w:t>Deep</w:t></w:r></w:p>\
<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"2\"/></w:numPr></w:pPr><w:r><w:t>Water</w:t></w:r></w:p>\
{table}{pic}\
<w:p><w:pPr><w:pStyle w:val=\"Heading2\"/></w:pPr><w:r><w:t>Second page</w:t></w:r><w:r><w:br w:type=\"page\"/></w:r><w:r><w:t>After the break</w:t></w:r></w:p>"
        )
    }

    fn rich_docx(dir: &TempDir) -> std::path::PathBuf {
        let p = dir.path("garden.docx");
        let png = fixtures::png(40, 20, [200, 30, 30]);
        make_docx(&p, &rich_body(), &[("word/media/image1.png", &png)], "<Relationship Id=\"rIdP\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/image1.png\"/>");
        p
    }

    #[test]
    fn a_word_file_becomes_a_pdf_with_its_words_table_and_picture() {
        let dir = TempDir::new("docx-pdf");
        let input = rich_docx(&dir);
        let out = ctx_run(|ctx| docx_to_pdf(&input, ctx)).unwrap();
        assert_eq!(out.outputs.len(), 1);
        let (text, pages, pictures) = fixtures::read_pdf(&out.outputs[0]);
        // The page break makes a second page.
        assert_eq!(pages, 2, "{text}");
        for w in ["Garden notes", "bold words", "red italic", "Tomatoes", "1.", "a)", "Deep", "2.", "Fruit", "Price and stock", "Apple", "1.10", "Nested", "Second page", "After the break", "Hatchling report", "Page 1 of 2", "Page 2 of 2"] {
            assert!(text.contains(w), "missing {w:?} in {text}");
        }
        assert!(text.contains('\u{2022}'), "bullet: {text}");
        assert!(pictures >= 1);
        // A4 from the section.
        let (w, h) = fixtures::page_size(&out.outputs[0]);
        assert!((w - 595.3).abs() < 1.0 && (h - 841.9).abs() < 1.0, "{w} x {h}");
    }

    #[test]
    fn long_documents_run_over_pages() {
        let dir = TempDir::new("docx-long");
        let p = dir.path("long.docx");
        let body: String = (0..200).map(|i| para(&format!("Line number {i} of a long letter that goes on and on."))).collect();
        make_docx(&p, &body, &[], "");
        let out = ctx_run(|ctx| docx_to_pdf(&p, ctx)).unwrap();
        let (text, pages, _) = fixtures::read_pdf(&out.outputs[0]);
        assert!(pages >= 5, "{pages}");
        assert!(text.contains("Line number 0 ") && text.contains("Line number 199 "));
        // A long table goes over pages too, with its header row again on each.
        let rows: String = (0..120).map(|i| format!("<w:tr><w:tc><w:p><w:r><w:t>Row {i}</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Value {i}</w:t></w:r></w:p></w:tc></w:tr>")).collect();
        let table = format!("<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"4000\"/><w:gridCol w:w=\"4000\"/></w:tblGrid><w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:t>Heading cell</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr>{rows}</w:tbl>");
        make_docx(&p, &table, &[], "");
        let out = ctx_run(|ctx| docx_to_pdf(&p, ctx)).unwrap();
        let (text, pages, _) = fixtures::read_pdf(&out.outputs[0]);
        assert!(pages >= 2, "{pages}");
        assert_eq!(text.matches("Heading cell").count(), pages, "{text}");
        assert!(text.contains("Row 119"));
    }

    #[test]
    fn words_markdown_and_web_page_come_out() {
        let dir = TempDir::new("docx-text");
        let input = rich_docx(&dir);
        let txt = ctx_run(|ctx| docx_to_text(&input, ctx)).unwrap();
        let text = std::fs::read_to_string(&txt.outputs[0]).unwrap();
        assert!(text.contains("Garden notes\n"), "{text}");
        assert!(text.contains("Plain words, bold words and red italic with a link."), "{text}");
        assert!(text.contains("1. Dig") && text.contains("Fruit\tPrice and stock"), "{text}");

        let md = ctx_run(|ctx| docx_to_markdown(&input, ctx)).unwrap();
        assert_eq!(md.outputs.len(), 2, "the note and its pictures folder");
        let text = std::fs::read_to_string(&md.outputs[0]).unwrap();
        assert!(text.starts_with("# Garden notes\n"), "{text}");
        assert!(text.contains("**bold words**") && text.contains("*red italic*") && text.contains("[link](https://example.com/)"), "{text}");
        assert!(text.contains("- Tomatoes\n- Beans") && text.contains("1. Dig\n   1. Deep"), "{text}");
        assert!(text.contains("| Fruit | Price and stock |  |\n| --- | --- | --- |"), "{text}");
        assert!(text.contains("## Second page"), "{text}");
        assert!(text.contains("](garden-pictures/picture-1.png)"), "{text}");
        assert!(md.outputs[1].join("picture-1.png").is_file());

        let html = ctx_run(|ctx| docx_to_html(&input, ctx)).unwrap();
        let page = std::fs::read_to_string(&html.outputs[0]).unwrap();
        assert!(page.contains("<title>Garden notes</title>") && page.contains("<h1>Garden notes</h1>"), "{page}");
        assert!(page.contains("<strong>bold words</strong>") && page.contains("<a href=\"https://example.com/\">link</a>"), "{page}");
        assert!(page.contains("<ul>") && page.contains("<ol>") && page.contains("rowspan=\"2\"") && page.contains("colspan=\"2\""), "{page}");
        assert!(page.contains("src=\"data:image/png;base64,"), "{page}");
    }

    #[test]
    fn cancel_stops_and_leaves_nothing() {
        let dir = TempDir::new("docx-cancel");
        let input = rich_docx(&dir);
        let cancel = AtomicBool::new(true);
        let progress = |_: f32, _: &str| {};
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        assert_eq!(docx_to_pdf(&input, &ctx).unwrap_err(), Fail::Cancelled);
        assert_eq!(docx_to_markdown(&input, &ctx).unwrap_err(), Fail::Cancelled);
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn broken_and_empty_files_fail_plainly() {
        let dir = TempDir::new("docx-bad");
        let p = dir.path("bad.docx");
        std::fs::write(&p, b"not a zip at all").unwrap();
        let e = ctx_run(|ctx| docx_to_pdf(&p, ctx)).unwrap_err();
        assert!(matches!(e, Fail::Msg(ref m) if m.contains("could not open")), "{e:?}");
        make_docx(&p, "", &[], "");
        // An empty document is one blank page, and has no words for a text file.
        let out = ctx_run(|ctx| docx_to_pdf(&p, ctx)).unwrap();
        assert_eq!(fixtures::read_pdf(&out.outputs[0]).1, 1);
        assert!(ctx_run(|ctx| docx_to_text(&p, ctx)).is_err());
    }

    #[test]
    fn numbers_and_bullets_are_formatted() {
        assert_eq!(format_number(4, "lowerRoman"), "iv");
        assert_eq!(format_number(14, "upperRoman"), "XIV");
        assert_eq!(format_number(28, "lowerLetter"), "bb");
        assert_eq!(format_number(3, "decimal"), "3");
        assert_eq!(bullet_char("\u{F0B7}", Some("Symbol")), "\u{2022}");
        assert_eq!(bullet_char("o", Some("Courier New")), "\u{25E6}");
    }
}
