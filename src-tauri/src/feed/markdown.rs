//! Markdown notes laid out as a PDF or saved as a web page.
//!
//! The PDF is drawn by `paper`: headings, paragraphs with bold, italic, code and links, lists
//! (also nested and numbered, and task lists), quotes, code blocks, rules, tables and
//! pictures that sit next to the note.

use super::naming::{self, write_new};
use super::paper::{BLACK, Face, GREY, PALE, Paper, Rgb};
use super::{Ctx, Fail, Outcome, Res, fail, images, pdf, tables};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 16 * 1024 * 1024;
const MARGIN: f32 = 56.0;
const BODY: f32 = 11.0;
const LINK: Rgb = [0.10, 0.36, 0.78];
const CODE: Rgb = [0.55, 0.16, 0.30];

fn read(path: &Path) -> Res<String> {
    if std::fs::metadata(path)?.len() > MAX_BYTES {
        return fail("That note is too long for me.");
    }
    Ok(tables::decode(&std::fs::read(path)?))
}

fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES
}

// ---------- A simple model of the note ----------

#[derive(Clone, Debug, PartialEq)]
struct Run {
    text: String,
    face: Face,
    color: Rgb,
    strike: bool,
    underline: bool,
}

#[derive(Debug)]
enum Block {
    /// Words. `level` is 1 to 6 for a heading and 0 for anything else.
    Text { runs: Vec<Run>, level: u8, indent: f32, marker: Option<String>, quote: u8 },
    Code { lines: Vec<String>, indent: f32 },
    Rule,
    Table { rows: Vec<Vec<Vec<Run>>> },
    Picture { path: PathBuf },
}

#[derive(Default)]
struct Reader {
    blocks: Vec<Block>,
    runs: Vec<Run>,
    bold: u32,
    italic: u32,
    strike: u32,
    link: u32,
    heading: u8,
    quote: u8,
    /// One entry for each list we are inside: the next number, or `None` for bullets.
    lists: Vec<Option<u64>>,
    marker: Option<String>,
    code: Option<String>,
    table: Option<Vec<Vec<Vec<Run>>>>,
    row: Vec<Vec<Run>>,
    /// Alt text of the picture being read, and where it points.
    picture: Option<(String, String)>,
}

impl Reader {
    fn push(&mut self, text: &str, mono: bool) {
        if let Some((alt, _)) = &mut self.picture {
            alt.push_str(text);
            return;
        }
        let face = if mono {
            Face::Mono
        } else if self.bold > 0 || self.heading > 0 {
            Face::Bold
        } else if self.italic > 0 {
            Face::Italic
        } else {
            Face::Regular
        };
        let color = if self.link > 0 {
            LINK
        } else if mono {
            CODE
        } else if self.quote > 0 {
            GREY
        } else {
            BLACK
        };
        let run = Run { text: text.to_string(), face, color, strike: self.strike > 0, underline: self.link > 0 };
        match self.runs.last_mut() {
            Some(last) if last.face == run.face && last.color == run.color && last.strike == run.strike && last.underline == run.underline => last.text.push_str(text),
            _ => self.runs.push(run),
        }
    }

    fn indent(&self) -> f32 {
        self.lists.len() as f32 * 18.0
    }

    /// Close the words read so far as one block.
    fn flush(&mut self) {
        let runs = std::mem::take(&mut self.runs);
        if self.table.is_some() {
            self.runs = runs;
            return;
        }
        let marker = self.marker.take();
        if runs.iter().all(|r| r.text.trim().is_empty()) && marker.is_none() {
            return;
        }
        self.blocks.push(Block::Text { runs, level: self.heading, indent: self.indent(), marker, quote: self.quote });
    }

    fn event(&mut self, event: Event, folder: Option<&Path>) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {}
                Tag::Heading { level, .. } => {
                    self.flush();
                    self.heading = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    };
                }
                Tag::BlockQuote(_) => {
                    self.flush();
                    self.quote += 1;
                }
                Tag::CodeBlock(kind) => {
                    self.flush();
                    let _ = matches!(kind, CodeBlockKind::Fenced(_));
                    self.code = Some(String::new());
                }
                Tag::List(first) => {
                    self.flush();
                    self.lists.push(first);
                }
                Tag::Item => {
                    self.flush();
                    self.marker = Some(match self.lists.last_mut() {
                        Some(Some(n)) => {
                            *n += 1;
                            format!("{}.", *n - 1)
                        }
                        _ => "•".to_string(),
                    });
                }
                Tag::Table(_) => {
                    self.flush();
                    self.table = Some(Vec::new());
                }
                Tag::TableHead | Tag::TableRow => self.row.clear(),
                Tag::TableCell => self.runs.clear(),
                Tag::Emphasis => self.italic += 1,
                Tag::Strong => self.bold += 1,
                Tag::Strikethrough => self.strike += 1,
                Tag::Link { .. } => self.link += 1,
                Tag::Image { dest_url, .. } => self.picture = Some((String::new(), dest_url.to_string())),
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => self.flush(),
                TagEnd::Heading(_) => {
                    self.flush();
                    self.heading = 0;
                }
                TagEnd::BlockQuote(_) => {
                    self.flush();
                    self.quote = self.quote.saturating_sub(1);
                }
                TagEnd::CodeBlock => {
                    if let Some(code) = self.code.take() {
                        let lines = code.trim_end_matches('\n').split('\n').map(|l| l.replace('\t', "    ")).collect();
                        self.blocks.push(Block::Code { lines, indent: self.indent() });
                    }
                }
                TagEnd::List(_) => {
                    self.flush();
                    self.lists.pop();
                }
                TagEnd::Item => self.flush(),
                TagEnd::TableCell => {
                    let cell = std::mem::take(&mut self.runs);
                    self.row.push(cell);
                }
                TagEnd::TableHead | TagEnd::TableRow => {
                    let row = std::mem::take(&mut self.row);
                    if let Some(table) = &mut self.table {
                        table.push(row);
                    }
                }
                TagEnd::Table => {
                    if let Some(rows) = self.table.take() {
                        self.runs.clear();
                        self.blocks.push(Block::Table { rows });
                    }
                }
                TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
                TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
                TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
                TagEnd::Link => self.link = self.link.saturating_sub(1),
                TagEnd::Image => {
                    if let Some((alt, dest)) = self.picture.take() {
                        match local_picture(&dest, folder) {
                            // A picture on its own line is drawn; one in the middle of a line is named.
                            Some(path) if self.table.is_none() => {
                                self.flush();
                                self.blocks.push(Block::Picture { path });
                            }
                            _ if !alt.trim().is_empty() => {
                                self.italic += 1;
                                self.push(&format!("[{}]", alt.trim()), false);
                                self.italic -= 1;
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            },
            Event::Text(t) => match &mut self.code {
                Some(code) => code.push_str(&t),
                None => self.push(&t, false),
            },
            Event::Code(t) => self.push(&t, true),
            Event::SoftBreak => self.push(" ", false),
            Event::HardBreak => self.push("\n", false),
            Event::Rule => {
                self.flush();
                self.blocks.push(Block::Rule);
            }
            Event::TaskListMarker(done) => {
                self.marker = Some(if done { "☑".into() } else { "☐".into() });
            }
            Event::InlineHtml(h) if h.to_ascii_lowercase().starts_with("<br") => self.push("\n", false),
            Event::FootnoteReference(name) => self.push(&format!("[{name}]"), false),
            _ => {}
        }
    }
}

/// A picture named in the note that is a file on this computer.
fn local_picture(dest: &str, folder: Option<&Path>) -> Option<PathBuf> {
    if dest.contains("://") || dest.starts_with("data:") {
        return None;
    }
    let dest = dest.split(['?', '#']).next().unwrap_or(dest).replace("%20", " ");
    let path = Path::new(&dest);
    let path = if path.is_absolute() { path.to_path_buf() } else { folder?.join(path) };
    let size = std::fs::metadata(&path).ok().filter(|m| m.is_file())?.len();
    (size <= 64 * 1024 * 1024).then_some(path)
}

fn blocks_of(text: &str, folder: Option<&Path>) -> Vec<Block> {
    let mut reader = Reader::default();
    for event in Parser::new_ext(text, options()) {
        reader.event(event, folder);
    }
    reader.flush();
    reader.blocks
}

// ---------- Laying it out ----------

/// One piece of a line: some words in one style, already measured.
struct Piece {
    text: String,
    run: usize,
    width: f32,
}

/// Break styled words into lines no wider than `max`.
fn lines_of(paper: &mut Paper, runs: &[Run], size: f32, max: f32) -> Vec<Vec<Piece>> {
    let size_of = |r: &Run| if r.face == Face::Mono { size * 0.92 } else { size };
    let mut lines: Vec<Vec<Piece>> = vec![Vec::new()];
    let mut used = 0.0f32;
    for (i, run) in runs.iter().enumerate() {
        let s = size_of(run);
        // Words and the gaps between them, in order.
        let mut parts: Vec<&str> = Vec::new();
        let mut start = 0;
        let mut was_space: Option<bool> = None;
        for (at, c) in run.text.char_indices() {
            let space = c == ' ' || c == '\n';
            if was_space != Some(space) || c == '\n' {
                if at > start {
                    parts.push(&run.text[start..at]);
                }
                start = at;
            }
            was_space = Some(space);
        }
        if start < run.text.len() {
            parts.push(&run.text[start..]);
        }
        for part in parts {
            if part == "\n" {
                lines.push(Vec::new());
                used = 0.0;
                continue;
            }
            let is_space = part.starts_with(' ');
            if is_space && used == 0.0 {
                continue;
            }
            let part = if is_space { " " } else { part };
            let width = paper.text_width(part, run.face, s);
            if !is_space && used > 0.0 && used + width > max {
                // The gap before the word stays on the old line, where it is not seen.
                lines.push(Vec::new());
                used = 0.0;
            }
            if !is_space && width > max {
                // One word longer than the line, such as a long link: cut it where it fits.
                let mut piece = String::new();
                for c in part.chars() {
                    piece.push(c);
                    if used + paper.text_width(&piece, run.face, s) > max && piece.chars().count() > 1 {
                        let last = piece.pop().unwrap();
                        let w = paper.text_width(&piece, run.face, s);
                        lines.last_mut().unwrap().push(Piece { text: std::mem::take(&mut piece), run: i, width: w });
                        lines.push(Vec::new());
                        used = 0.0;
                        piece.push(last);
                    }
                }
                let w = paper.text_width(&piece, run.face, s);
                used += w;
                lines.last_mut().unwrap().push(Piece { text: piece, run: i, width: w });
                continue;
            }
            used += width;
            match lines.last_mut().unwrap().last_mut() {
                Some(last) if last.run == i => {
                    last.text.push_str(part);
                    last.width += width;
                }
                _ => lines.last_mut().unwrap().push(Piece { text: part.to_string(), run: i, width }),
            }
        }
    }
    // A gap at the end of a line takes no room.
    for line in &mut lines {
        if let Some(last) = line.last_mut() {
            if last.text.ends_with(' ') && last.text.trim().is_empty() {
                line.pop();
            }
        }
    }
    lines
}

fn draw_line(paper: &mut Paper, line: &[Piece], runs: &[Run], x: f32, baseline: f32, size: f32) {
    let mut x = x;
    for piece in line {
        let run = &runs[piece.run];
        let s = if run.face == Face::Mono { size * 0.92 } else { size };
        let shown = piece.text.trim_end();
        if run.face == Face::Mono && !shown.is_empty() {
            let w = paper.text_width(shown, run.face, s);
            paper.round_rect(x - 1.5, baseline - s * 0.82, w + 3.0, s * 1.12, 2.0, PALE);
        }
        let w = paper.text(x, baseline, &piece.text, run.face, s, run.color);
        let w = if w == 0.0 { piece.width } else { w };
        if run.strike || run.underline {
            let shown_w = paper.text_width(shown, run.face, s);
            let y = if run.strike { baseline - s * 0.28 } else { baseline + s * 0.14 };
            paper.line(x, y, x + shown_w, y, s * 0.055, run.color);
        }
        x += w;
    }
}

struct Layout {
    paper: Paper,
    y: f32,
}

impl Layout {
    fn bottom(&self) -> f32 {
        self.paper.height - MARGIN
    }

    /// Make sure `need` points fit on this page, or start the next.
    fn room(&mut self, need: f32) {
        if self.y + need > self.bottom() && self.y > MARGIN + 0.5 {
            self.paper.page();
            self.y = MARGIN;
        }
    }

    fn gap(&mut self, points: f32) {
        // No gap at the very top of a page.
        if self.y > MARGIN + 0.5 {
            self.y += points;
        }
    }

    fn words(&mut self, runs: &[Run], level: u8, indent: f32, marker: Option<&str>, quote: u8) {
        let (size, before, after) = match level {
            1 => (24.0, 20.0, 10.0),
            2 => (18.0, 18.0, 8.0),
            3 => (14.0, 14.0, 6.0),
            4..=6 => (12.0, 12.0, 5.0),
            _ => (BODY, 0.0, if marker.is_some() || indent > 0.0 { 4.0 } else { 9.0 }),
        };
        let lead = size * if level > 0 { 1.25 } else { 1.5 };
        let left = MARGIN + indent + quote as f32 * 14.0;
        let room = self.paper.width - MARGIN - left;
        let lines = lines_of(&mut self.paper, runs, size, room);
        self.gap(before);
        // A heading stays with the first lines under it.
        self.room(if level > 0 { lead + 3.0 * BODY * 1.5 } else { lead });
        for (i, line) in lines.iter().enumerate() {
            self.room(lead);
            let baseline = self.y + size * 1.0;
            if i == 0 {
                if let Some(marker) = marker {
                    self.paper.text_right(left - 6.0, baseline, marker, Face::Regular, size, GREY);
                }
            }
            for q in 0..quote {
                let x = MARGIN + indent + q as f32 * 14.0 + 3.0;
                self.paper.line(x, self.y - 1.0, x, self.y + lead - 1.0, 2.0, [0.80, 0.81, 0.85]);
            }
            draw_line(&mut self.paper, line, runs, left, baseline, size);
            self.y += lead;
        }
        if level == 1 || level == 2 {
            let y = self.y + 3.0;
            self.paper.line(MARGIN, y, self.paper.width - MARGIN, y, 0.6, [0.84, 0.85, 0.88]);
            self.y += 4.0;
        }
        self.y += after;
    }

    fn code(&mut self, lines: &[String], indent: f32) {
        let size = 9.5;
        let lead = size * 1.45;
        let left = MARGIN + indent;
        let width = self.paper.width - MARGIN - left;
        // Long lines carry on underneath.
        let mut wrapped: Vec<String> = Vec::new();
        for line in lines {
            let mut rest: &str = line;
            loop {
                if self.paper.text_width(rest, Face::Mono, size) <= width - 20.0 || rest.chars().count() < 2 {
                    wrapped.push(rest.to_string());
                    break;
                }
                // Mono letters are all as wide as each other.
                let per = self.paper.text_width("0", Face::Mono, size).max(1.0);
                let fit = (((width - 20.0) / per) as usize).max(1);
                let cut = rest.char_indices().nth(fit).map(|(i, _)| i).unwrap_or(rest.len());
                wrapped.push(rest[..cut].to_string());
                rest = &rest[cut..];
                if rest.is_empty() {
                    break;
                }
            }
        }
        self.gap(2.0);
        let mut at = 0;
        while at < wrapped.len() {
            self.room(lead + 16.0);
            let fit = (((self.bottom() - self.y - 16.0) / lead) as usize).max(1);
            let part = &wrapped[at..(at + fit).min(wrapped.len())];
            let height = part.len() as f32 * lead + 14.0;
            self.paper.round_rect(left, self.y, width, height, 5.0, [0.955, 0.957, 0.968]);
            for (i, line) in part.iter().enumerate() {
                self.paper.text(left + 10.0, self.y + 7.0 + i as f32 * lead + size, line, Face::Mono, size, BLACK);
            }
            self.y += height;
            at += part.len();
            if at < wrapped.len() {
                self.paper.page();
                self.y = MARGIN;
            }
        }
        self.y += 11.0;
    }

    fn table(&mut self, rows: &[Vec<Vec<Run>>]) {
        let size = 10.0;
        let lead = size * 1.4;
        let pad = 6.0;
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let full = self.paper.width - 2.0 * MARGIN;
        // Each column as wide as its widest cell, then shared out to fill or fit the page.
        let mut natural = vec![24.0f32; columns];
        for (r, row) in rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                let w: f32 = cell.iter().map(|run| self.paper.text_width(&run.text, if r == 0 { Face::Bold } else { run.face }, size)).sum();
                natural[c] = natural[c].max(w + 2.0 * pad);
            }
        }
        let total: f32 = natural.iter().sum();
        let widths: Vec<f32> = if total <= full {
            natural
        } else {
            // Narrow columns keep their width; the wide ones share what is left.
            let fair = full / columns as f32;
            let small: f32 = natural.iter().filter(|w| **w <= fair).sum();
            let big: f32 = natural.iter().filter(|w| **w > fair).sum();
            natural.iter().map(|w| if *w <= fair { *w } else { (*w / big * (full - small)).max(40.0) }).collect()
        };
        self.gap(2.0);
        for (r, row) in rows.iter().enumerate() {
            let cells: Vec<(Vec<Run>, Vec<Vec<Piece>>)> = (0..columns)
                .map(|c| {
                    let mut runs = row.get(c).cloned().unwrap_or_default();
                    if r == 0 {
                        runs.iter_mut().for_each(|run| run.face = if run.face == Face::Mono { Face::Mono } else { Face::Bold });
                    }
                    let lines = lines_of(&mut self.paper, &runs, size, widths[c] - 2.0 * pad);
                    (runs, lines)
                })
                .collect();
            let height = cells.iter().map(|(_, l)| l.len().max(1)).max().unwrap_or(1) as f32 * lead + 2.0 * pad - 2.0;
            self.room(height);
            let table_width: f32 = widths.iter().sum();
            if r == 0 {
                self.paper.rect(MARGIN, self.y, table_width, height, [0.945, 0.947, 0.960]);
            }
            let mut x = MARGIN;
            for (c, (runs, lines)) in cells.iter().enumerate() {
                for (i, line) in lines.iter().enumerate() {
                    draw_line(&mut self.paper, line, runs, x + pad, self.y + pad - 1.0 + i as f32 * lead + size, size);
                }
                x += widths[c];
            }
            self.y += height;
            self.paper.line(MARGIN, self.y, MARGIN + table_width, self.y, if r == 0 { 0.9 } else { 0.4 }, [0.80, 0.81, 0.85]);
        }
        self.y += 12.0;
    }

    fn picture(&mut self, path: &Path) {
        let Ok(img) = images::load(path) else { return };
        // A dot on screen is three quarters of a point on paper.
        let (mut w, mut h) = (img.width() as f32 * 0.75, img.height() as f32 * 0.75);
        let (max_w, max_h) = (self.paper.width - 2.0 * MARGIN, self.paper.height - 2.0 * MARGIN);
        let scale = (max_w / w).min(max_h / h).min(1.0);
        w *= scale;
        h *= scale;
        self.room(h);
        // No need to keep more dots than print can show.
        let long = (w.max(h) / 72.0 * 200.0) as u32;
        let img = if img.width().max(img.height()) > long.max(64) { images::resize_to(&img, ((img.width() as f32 * long as f32 / img.width().max(img.height()) as f32) as u32).max(1), ((img.height() as f32 * long as f32 / img.width().max(img.height()) as f32) as u32).max(1)).unwrap_or(img) } else { img };
        self.paper.image(&img, MARGIN, self.y, w, h);
        self.y += h + 10.0;
    }
}

/// Lay Markdown text out on A4 pages.
pub fn layout(text: &str, folder: Option<&Path>, ctx: &Ctx) -> Res<(lopdf::Document, usize)> {
    let blocks = blocks_of(text, folder);
    if blocks.is_empty() {
        return fail("This note is empty.");
    }
    let mut paper = Paper::a4();
    paper.page();
    let mut out = Layout { paper, y: MARGIN };
    let total = blocks.len();
    for (i, block) in blocks.iter().enumerate() {
        ctx.tick(0.1 + 0.75 * i as f32 / total as f32, "Laying out the pages")?;
        match block {
            Block::Text { runs, level, indent, marker, quote } => out.words(runs, *level, *indent, marker.as_deref(), *quote),
            Block::Code { lines, indent } => out.code(lines, *indent),
            Block::Rule => {
                out.gap(6.0);
                out.room(10.0);
                out.paper.line(MARGIN, out.y, out.paper.width - MARGIN, out.y, 0.8, [0.80, 0.81, 0.85]);
                out.y += 14.0;
            }
            Block::Table { rows } => out.table(rows),
            Block::Picture { path } => out.picture(path),
        }
    }
    let pages = out.paper.pages();
    Ok((out.paper.finish(), pages))
}

pub fn to_pdf(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    let text = read(input)?;
    let (mut doc, pages) = layout(&text, input.parent(), ctx)?;
    ctx.tick(0.9, "Saving")?;
    let path = pdf::save(&mut doc, &ctx.dir_for(input), &naming::stem(input))?;
    Ok(Outcome { outputs: vec![path], note: Some(if pages == 1 { "1 page".into() } else { format!("{pages} pages") }), ..Default::default() })
}

// ---------- A web page ----------

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The words of the first heading, for the name of the page.
fn title_of(text: &str) -> Option<String> {
    let mut inside = false;
    let mut title = String::new();
    for event in Parser::new_ext(text, options()) {
        match event {
            Event::Start(Tag::Heading { .. }) => inside = true,
            Event::End(TagEnd::Heading(_)) if inside => break,
            Event::Text(t) | Event::Code(t) if inside => title.push_str(&t),
            _ => {}
        }
    }
    let title = title.trim().to_string();
    (!title.is_empty()).then_some(title)
}

const STYLE: &str = "\
:root{color-scheme:light dark;--ink:#17171c;--soft:#6b6e78;--line:#d9dae0;--wash:#f3f3f7;--link:#1a5cc7;--paper:#fff}\
@media (prefers-color-scheme:dark){:root{--ink:#ececf1;--soft:#a0a3ad;--line:#35363d;--wash:#222329;--link:#8ab4ff;--paper:#17171c}}\
*{box-sizing:border-box}\
body{margin:0;background:var(--paper);color:var(--ink);font:17px/1.65 'Segoe UI',system-ui,-apple-system,Helvetica,Arial,sans-serif}\
main{max-width:46rem;margin:0 auto;padding:3rem 1.5rem 5rem}\
h1,h2,h3,h4,h5,h6{line-height:1.25;margin:2em 0 .6em}\
h1{font-size:2.1em;margin-top:0}h1,h2{padding-bottom:.3em;border-bottom:1px solid var(--line)}h2{font-size:1.5em}h3{font-size:1.2em}\
a{color:var(--link)}\
img{max-width:100%;height:auto;border-radius:6px}\
code,pre{font-family:Consolas,'SF Mono',Menlo,monospace;font-size:.88em}\
code{background:var(--wash);padding:.12em .35em;border-radius:4px}\
pre{background:var(--wash);padding:1em 1.2em;border-radius:8px;overflow:auto}pre code{background:none;padding:0}\
blockquote{margin:1.2em 0;padding:.1em 1.2em;border-left:3px solid var(--line);color:var(--soft)}\
table{border-collapse:collapse;display:block;overflow:auto;margin:1.2em 0}\
th,td{border-bottom:1px solid var(--line);padding:.5em .9em;text-align:left}th{background:var(--wash)}\
hr{border:0;border-top:1px solid var(--line);margin:2.2em 0}\
li{margin:.25em 0}li:has(>input[type=checkbox]){list-style:none;margin-left:-1.4em}\
@media print{main{padding:0;max-width:none}}";

/// Markdown as one web page that needs nothing else. Scripts in the note cannot run in it.
pub fn page(text: &str, fallback_title: &str) -> String {
    let mut body = String::with_capacity(text.len() * 2);
    pulldown_cmark::html::push_html(&mut body, Parser::new_ext(text, options()));
    let title = title_of(text).unwrap_or_else(|| fallback_title.to_string());
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src * data: file:; media-src * file:; style-src 'unsafe-inline'\">\n<title>{}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n<main>\n{}</main>\n</body>\n</html>\n",
        escape(&title),
        body
    )
}

pub fn to_html(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    let text = read(input)?;
    if text.trim().is_empty() {
        return fail("This note is empty.");
    }
    ctx.tick(0.5, "Writing the page")?;
    let html = page(&text, &naming::stem(input));
    let path = write_new(&ctx.dir_for(input), &naming::stem(input), "html", html.as_bytes()).map_err(|e| match e {
        Fail::Msg(m) => Fail::Msg(m),
        other => other,
    })?;
    Ok(Outcome { outputs: vec![path], note: Some("Web page saved".into()), ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    use serde_json::json;

    const NOTE: &str = "# Trip plan\n\nPack **light** and *early*. See the [map](https://example.com) and run `go`.\n\n## Things\n\n- Tent\n- Stove\n  - Gas\n1. First\n2. Second\n\n- [x] Booked\n- [ ] Paid\n\n> Leave no trace.\n\n```sh\necho hello\n```\n\n| Day | Place |\n| --- | ----- |\n| Mon | Lake |\n| Tue | Peak |\n\n---\n\nThe end ~~maybe~~.\n";

    fn text_of(block: &Block) -> String {
        match block {
            Block::Text { runs, .. } => runs.iter().map(|r| r.text.as_str()).collect(),
            _ => String::new(),
        }
    }

    #[test]
    fn the_note_is_read_into_blocks() {
        let blocks = blocks_of(NOTE, None);
        let Block::Text { runs, level, .. } = &blocks[0] else { panic!() };
        assert_eq!((*level, runs[0].text.as_str(), runs[0].face), (1, "Trip plan", Face::Bold));
        let Block::Text { runs, level: 0, .. } = &blocks[1] else { panic!() };
        let styled: Vec<(&str, Face)> = runs.iter().map(|r| (r.text.as_str(), r.face)).collect();
        assert_eq!(styled[..4], [("Pack ", Face::Regular), ("light", Face::Bold), (" and ", Face::Regular), ("early", Face::Italic)]);
        let link = runs.iter().find(|r| r.text == "map").unwrap();
        assert!(link.underline && link.color == LINK);
        assert_eq!(runs.iter().find(|r| r.text == "go").unwrap().face, Face::Mono);

        let markers: Vec<(String, Option<&str>, f32)> = blocks.iter().filter_map(|b| if let Block::Text { marker, indent, .. } = b { Some((text_of(b), marker.as_deref(), *indent)) } else { None }).filter(|(_, m, _)| m.is_some()).collect();
        assert_eq!(markers[0], ("Tent".to_string(), Some("•"), 18.0));
        assert_eq!(markers[2], ("Gas".to_string(), Some("•"), 36.0));
        assert_eq!(markers[3], ("First".to_string(), Some("1."), 18.0));
        assert_eq!(markers[4], ("Second".to_string(), Some("2."), 18.0));
        assert_eq!(markers[5], ("Booked".to_string(), Some("☑"), 18.0));
        assert_eq!(markers[6], ("Paid".to_string(), Some("☐"), 18.0));

        assert!(blocks.iter().any(|b| matches!(b, Block::Text { quote: 1, .. } if text_of(b) == "Leave no trace.")));
        assert!(blocks.iter().any(|b| matches!(b, Block::Code { lines, .. } if lines == &["echo hello"])));
        assert!(blocks.iter().any(|b| matches!(b, Block::Rule)));
        let Some(Block::Table { rows }) = blocks.iter().find(|b| matches!(b, Block::Table { .. })) else { panic!() };
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2][1][0].text, "Peak");
        let Some(Block::Text { runs, .. }) = blocks.last() else { panic!() };
        assert!(runs.iter().any(|r| r.strike && r.text == "maybe"));
    }

    #[test]
    fn markdown_becomes_a_pdf_with_its_words() {
        let dir = TempDir::new("md-pdf");
        let note = dir.path("trip.md");
        std::fs::write(&note, NOTE).unwrap();
        assert_eq!(crate::feed::inspect(&[note.clone()]).actions[0].id, "md.pdf");
        let out = run_now("md.pdf", &[note], json!({})).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "trip.pdf");
        assert_eq!(out.note.as_deref(), Some("1 page"));
        let doc = lopdf::Document::load(&out.outputs[0]).unwrap();
        assert_eq!(doc.get_pages().len(), 1);
        let words = doc.extract_text(&[1]).unwrap();
        for word in ["Trip plan", "light", "Tent", "Gas", "Second", "Leave no trace.", "echo hello", "Place", "Peak", "The end"] {
            assert!(words.contains(word), "{word} in {words}");
        }
        // Our own reader, which other actions use, finds the words too.
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let progress = |_: f32, _: &str| {};
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        assert!(pdf::read_text(&out.outputs[0], &ctx).unwrap().contains("Trip plan"));
    }

    #[test]
    fn long_notes_run_over_pages_and_long_words_are_cut() {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let progress = |_: f32, _: &str| {};
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        let mut text = String::from("# Long\n\n");
        for i in 0..120 {
            text.push_str(&format!("Paragraph {i} has a few words in it so that it wraps over more than one line on the page when laid out.\n\n"));
        }
        text.push_str(&format!("https://example.com/{}\n\n```\n{}\n```\n", "a".repeat(400), "x".repeat(300)));
        let (doc, pages) = layout(&text, None, &ctx).unwrap();
        assert!(pages >= 4, "{pages} pages");
        assert_eq!(doc.get_pages().len(), pages);

        // Nothing is wider than the page: every line fits between the margins.
        let mut paper = Paper::a4();
        let runs = vec![Run { text: format!("word {} word", "b".repeat(300)), face: Face::Regular, color: BLACK, strike: false, underline: false }];
        let lines = lines_of(&mut paper, &runs, BODY, 400.0);
        assert!(lines.len() >= 4);
        for line in &lines {
            let w: f32 = line.iter().map(|p| p.width).sum();
            assert!(w <= 400.5, "{w}");
        }
        let all: String = lines.iter().flat_map(|l| l.iter().map(|p| p.text.as_str())).collect();
        assert_eq!(all.matches('b').count(), 300);
        assert!(layout("   \n", None, &ctx).is_err());
    }

    #[test]
    fn pictures_beside_the_note_are_drawn() {
        let dir = TempDir::new("md-pic");
        image::RgbImage::from_pixel(200, 100, image::Rgb([200, 30, 30])).save(dir.path("shot.png")).unwrap();
        let note = dir.path("with picture.md");
        std::fs::write(&note, "Look:\n\n![a red box](shot.png)\n\n![far away](https://example.com/x.png)\n").unwrap();
        let out = run_now("md.pdf", &[note], json!({})).unwrap();
        let doc = lopdf::Document::load(&out.outputs[0]).unwrap();
        let pictures = doc.objects.values().filter(|o| o.as_stream().is_ok_and(|s| s.dict.get(b"Subtype").and_then(|t| t.as_name()).is_ok_and(|n| n == b"Image"))).count();
        assert_eq!(pictures, 1);
        // The picture that is not on this computer is named, not fetched.
        assert!(doc.extract_text(&[1]).unwrap().contains("[far away]"));
    }

    #[test]
    fn markdown_becomes_a_web_page() {
        let dir = TempDir::new("md-html");
        let note = dir.path("trip.md");
        std::fs::write(&note, format!("{NOTE}\n<script>alert(1)</script>\n")).unwrap();
        let out = run_now("md.html", &[note], json!({})).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "trip.html");
        let html = std::fs::read_to_string(&out.outputs[0]).unwrap();
        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("<title>Trip plan</title>"));
        assert!(html.contains("<h1>Trip plan</h1>") && html.contains("<strong>light</strong>") && html.contains("<table>") && html.contains("<del>maybe</del>"));
        assert!(html.contains("<a href=\"https://example.com\">map</a>"));
        assert!(html.contains("type=\"checkbox\""));
        // Scripts in a note cannot run: the page forbids them.
        assert!(html.contains("Content-Security-Policy") && html.contains("default-src 'none'"));
        assert!(!html.contains("script-src"));
        assert_eq!(page("no heading here", "my <note>").matches("<title>my &lt;note&gt;</title>").count(), 1);
        let empty = dir.path("empty.md");
        std::fs::write(&empty, "\n").unwrap();
        assert!(run_now("md.html", &[empty], json!({})).is_err());
    }
}
