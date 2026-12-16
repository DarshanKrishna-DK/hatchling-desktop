//! Words from one kind of file to another: plain text, Markdown and web pages (HTML) between
//! each other and to PDF, and Word files (through `office_docx`) to all of them.
//!
//! Markdown is the middle: plain text and web pages become Markdown first, and Markdown is
//! laid out as a PDF or a page by `markdown`.

// The coordinator wires these into the actions list; until then only the tests reach them.

use super::naming::{self, write_new};
use super::office::{OfficeKind, sniff_office};
use super::{Ctx, Fail, Outcome, Res, fail, markdown, office, office_docx, pdf, tables};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::path::Path;

const MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocKind {
    Text,
    Markdown,
    Html,
    Docx,
}

/// What a file of each kind can become, as (value, label) for a choice. The best first.
pub fn targets_for(kind: DocKind) -> &'static [(&'static str, &'static str)] {
    match kind {
        DocKind::Text => &[("pdf", "PDF"), ("md", "Markdown"), ("html", "Web page")],
        DocKind::Markdown => &[("pdf", "PDF"), ("html", "Web page"), ("txt", "Plain text")],
        DocKind::Html => &[("pdf", "PDF"), ("md", "Markdown"), ("txt", "Plain text")],
        DocKind::Docx => &[("pdf", "PDF"), ("txt", "Plain text"), ("md", "Markdown"), ("html", "Web page")],
    }
}

fn has_ext(path: &Path, exts: &[&str]) -> bool {
    path.extension().and_then(|e| e.to_str()).map(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x))).unwrap_or(false)
}

/// Say what kind of words the file holds. `head` is the start of the file. A web page is
/// known by its first tag; Markdown by its name (inside it is plain text).
pub fn sniff(path: &Path, head: &[u8]) -> Option<DocKind> {
    if head.starts_with(b"PK\x03\x04") {
        return (sniff_office(path) == Some(OfficeKind::Docx)).then_some(DocKind::Docx);
    }
    if head.is_empty() || head.contains(&0) {
        return None;
    }
    let text = tables::decode(head);
    let start = text.trim_start_matches('\u{feff}').trim_start().to_ascii_lowercase();
    let start = start.strip_prefix("<?xml").map(|r| r.split_once("?>").map(|(_, b)| b.trim_start().to_string()).unwrap_or_default()).unwrap_or(start);
    if start.starts_with("<!doctype html") || start.starts_with("<html") || (has_ext(path, &["html", "htm", "xhtml"]) && start.starts_with('<')) {
        return Some(DocKind::Html);
    }
    if has_ext(path, &["md", "markdown", "mdown", "mkd"]) {
        return Some(DocKind::Markdown);
    }
    if std::str::from_utf8(head).is_ok() || head.len() >= 8192 {
        return Some(DocKind::Text);
    }
    None
}

pub fn kind_of(input: &Path) -> Option<DocKind> {
    use std::io::Read;
    let mut head = vec![0u8; 8192];
    let n = std::fs::File::open(input).and_then(|mut f| f.read(&mut head)).ok()?;
    sniff(input, &head[..n])
}

fn read(path: &Path) -> Res<String> {
    if std::fs::metadata(path)?.len() > MAX_BYTES {
        return fail("That file is too long for me.");
    }
    Ok(tables::decode(&std::fs::read(path)?).trim_start_matches('\u{feff}').to_string())
}

// ---------- Plain text to Markdown ----------

/// Plain text as Markdown that shows the same words: marks that Markdown would read are
/// escaped, and line breaks are kept.
pub fn text_to_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for para in text.replace("\r\n", "\n").replace('\r', "\n").split("\n\n") {
        let lines: Vec<&str> = para.lines().filter(|l| !l.trim().is_empty()).collect();
        if lines.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                // A backslash at the end of a line keeps the line break.
                out.push_str("\\\n");
            }
            out.push_str(&escape_line(line.trim_end()));
        }
    }
    out.push('\n');
    out
}

fn escape_line(line: &str) -> String {
    // Leading spaces would make a code block: keep them as hard spaces.
    let lead = line.len() - line.trim_start().len();
    let body = line.trim_start();
    let mut out: String = "\u{a0}".repeat(lead.min(16));
    for c in body.chars() {
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|' | '~' | '!') {
            out.push('\\');
        }
        out.push(c);
    }
    // A line that starts like a list or a rule: escape its first mark.
    let first = out.trim_start_matches('\u{a0}');
    let at = out.len() - first.len();
    if first.starts_with(['-', '+', '=']) {
        out.insert(at, '\\');
    } else {
        let digits = first.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && first[digits..].starts_with(['.', ')']) {
            out.insert(at + digits, '\\');
        }
    }
    out
}

// ---------- Markdown to plain text ----------

/// The words of a Markdown note, without the marks. Lists keep a dash, tables a tab between
/// cells, and links their address after the words when it says something new.
pub fn markdown_to_text(md: &str) -> String {
    let mut out = String::new();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut link: Option<(String, usize)> = None;
    let mut cell = 0usize;
    let end_block = |out: &mut String| {
        while out.ends_with([' ', '\t']) {
            out.pop();
        }
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push_str(if out.ends_with('\n') { "\n" } else { "\n\n" });
        }
    };
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for event in Parser::new_ext(md, options) {
        match event {
            Event::Start(Tag::Item) => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(&"  ".repeat(lists.len().saturating_sub(1)));
                match lists.last_mut() {
                    Some(Some(n)) => {
                        out.push_str(&format!("{n}. "));
                        *n += 1;
                    }
                    _ => out.push_str("- "),
                }
            }
            Event::Start(Tag::List(first)) => {
                if !lists.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                lists.push(first);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
                if lists.is_empty() {
                    end_block(&mut out);
                }
            }
            Event::End(TagEnd::Item) => {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Event::Start(Tag::Link { dest_url, .. }) | Event::Start(Tag::Image { dest_url, .. }) => link = Some((dest_url.to_string(), out.len())),
            Event::End(TagEnd::Link) | Event::End(TagEnd::Image) => {
                if let Some((url, at)) = link.take() {
                    let words = out[at..].to_string();
                    if !url.is_empty() && words.trim() != url && !url.starts_with('#') {
                        out.push_str(&format!(" ({url})"));
                    }
                }
            }
            Event::End(TagEnd::Paragraph) | Event::End(TagEnd::Heading(_)) | Event::End(TagEnd::BlockQuote(_)) | Event::End(TagEnd::CodeBlock) => {
                if lists.is_empty() {
                    end_block(&mut out);
                } else if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Event::Start(Tag::TableRow) | Event::Start(Tag::TableHead) => cell = 0,
            Event::Start(Tag::TableCell) => {
                if cell > 0 {
                    out.push('\t');
                }
                cell += 1;
            }
            Event::End(TagEnd::TableRow) | Event::End(TagEnd::TableHead) => out.push('\n'),
            Event::End(TagEnd::Table) => end_block(&mut out),
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::Html(t) | Event::InlineHtml(t) => out.push_str(&strip_tags(&t)),
            Event::SoftBreak => out.push(' '),
            Event::HardBreak => out.push('\n'),
            Event::Rule => {
                end_block(&mut out);
                out.push_str("----------\n\n");
            }
            Event::TaskListMarker(done) => out.push_str(if done { "[x] " } else { "[ ] " }),
            _ => {}
        }
    }
    let mut text = out.trim_end().to_string();
    text.push('\n');
    text
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in s.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

// ---------- Web pages to Markdown ----------

/// One piece of a web page: a tag or the words between tags.
enum Token {
    Open { name: String, attrs: Vec<(String, String)> },
    Close(String),
    Text(String),
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "hellip" => '…',
        "mdash" => '\u{2014}',
        "ndash" => '\u{2013}',
        "lsquo" | "rsquo" => '\'',
        "ldquo" | "rdquo" => '"',
        "bull" => '•',
        "middot" => '·',
        "euro" => '€',
        "pound" => '£',
        "times" => '×',
        _ => {
            let n = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")).and_then(|h| u32::from_str_radix(h, 16).ok()).or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))?;
            return char::from_u32(n);
        }
    })
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find(';').filter(|j| *j <= 10).and_then(|j| entity(&after[..j]).map(|c| (j, c))) {
            Some((j, c)) => {
                out.push(c);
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

fn tokens(html: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut rest = html;
    // Inside these, everything up to the closing tag is left out.
    let mut skip_until: Option<String> = None;
    while !rest.is_empty() {
        if let Some(end) = &skip_until {
            let close = format!("</{end}");
            match rest.to_ascii_lowercase().find(&close) {
                Some(i) => {
                    rest = &rest[i..];
                    skip_until = None;
                }
                None => break,
            }
            continue;
        }
        let Some(i) = rest.find('<') else {
            out.push(Token::Text(decode_entities(rest)));
            break;
        };
        if i > 0 {
            out.push(Token::Text(decode_entities(&rest[..i])));
        }
        rest = &rest[i..];
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map(|j| &r[j + 3..]).unwrap_or("");
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            rest = rest.find('>').map(|j| &rest[j + 1..]).unwrap_or("");
            continue;
        }
        // Find the end of the tag, minding quotes.
        let bytes = rest.as_bytes();
        let mut j = 1;
        let mut quote = 0u8;
        while j < bytes.len() {
            let b = bytes[j];
            if quote != 0 {
                if b == quote {
                    quote = 0;
                }
            } else if b == b'"' || b == b'\'' {
                quote = b;
            } else if b == b'>' {
                break;
            }
            j += 1;
        }
        let inner = &rest[1..j.min(rest.len())];
        rest = if j < rest.len() { &rest[j + 1..] } else { "" };
        if let Some(name) = inner.strip_prefix('/') {
            out.push(Token::Close(name.trim().to_ascii_lowercase()));
            continue;
        }
        let name: String = inner.chars().take_while(|c| !c.is_whitespace() && *c != '/').collect::<String>().to_ascii_lowercase();
        if name.is_empty() || !name.chars().next().unwrap().is_ascii_alphabetic() {
            out.push(Token::Text(decode_entities(&format!("<{inner}>"))));
            continue;
        }
        let attrs = attributes(&inner[name.len()..]);
        if matches!(name.as_str(), "script" | "style" | "head" | "noscript" | "template" | "svg" | "iframe" | "object" | "title") && !inner.ends_with('/') {
            skip_until = Some(name);
            continue;
        }
        out.push(Token::Open { name, attrs });
    }
    out
}

fn attributes(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s.trim().trim_end_matches('/');
    while !rest.is_empty() {
        rest = rest.trim_start();
        let name: String = rest.chars().take_while(|c| !c.is_whitespace() && *c != '=').collect();
        if name.is_empty() {
            break;
        }
        rest = rest[name.len()..].trim_start();
        let mut value = String::new();
        if let Some(r) = rest.strip_prefix('=') {
            let r = r.trim_start();
            if let Some(q) = r.chars().next().filter(|c| *c == '"' || *c == '\'') {
                let body = &r[1..];
                let end = body.find(q).unwrap_or(body.len());
                value = body[..end].to_string();
                rest = body.get(end + 1..).unwrap_or("");
            } else {
                let end = r.find(char::is_whitespace).unwrap_or(r.len());
                value = r[..end].to_string();
                rest = &r[end..];
            }
        }
        out.push((name.to_ascii_lowercase(), decode_entities(&value)));
    }
    out
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// Words for inside Markdown: marks escaped, runs of space made one.
fn md_words(s: &str, pre: bool) -> String {
    if pre {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() && c != '\u{a0}' {
            space = true;
            continue;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        if space && out.is_empty() {
            // Words that start after a tag keep one space before them.
            out.push(' ');
        }
        space = false;
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '|') {
            out.push('\\');
        }
        out.push(c);
    }
    if space {
        out.push(' ');
    }
    out
}

struct Md {
    out: String,
    /// Open lists: None for bullets, the next number for numbered ones.
    lists: Vec<Option<u64>>,
    pre: u32,
    quote: u32,
    links: Vec<Option<String>>,
    table: Option<Vec<Vec<String>>>,
    cell: Option<String>,
    head_rows: usize,
}

impl Md {
    /// Where words go now: a table cell or the page.
    fn sink(&mut self) -> &mut String {
        match &mut self.cell {
            Some(c) => c,
            None => &mut self.out,
        }
    }

    fn push(&mut self, s: &str) {
        let quote = self.quote;
        let at_line_start = self.cell.is_none() && (self.out.is_empty() || self.out.ends_with('\n'));
        if at_line_start && quote > 0 && !s.is_empty() {
            self.out.push_str(&"> ".repeat(quote as usize));
        }
        let s = if at_line_start && self.pre == 0 { s.trim_start() } else { s };
        self.sink().push_str(s);
    }

    /// End the block in progress with an empty line.
    fn block(&mut self) {
        if self.cell.is_some() {
            self.sink().push(' ');
            return;
        }
        while self.out.ends_with([' ', '\t']) {
            self.out.pop();
        }
        if self.out.is_empty() || self.out.ends_with("\n\n") {
            return;
        }
        let q = "> ".repeat(self.quote as usize);
        if self.out.ends_with('\n') {
            self.out.push_str(q.trim_end());
            self.out.push('\n');
        } else {
            self.out.push('\n');
            if self.lists.is_empty() {
                self.out.push_str(q.trim_end());
                self.out.push('\n');
            }
        }
    }

    fn line(&mut self) {
        if self.cell.is_some() {
            self.sink().push(' ');
            return;
        }
        while self.out.ends_with([' ', '\t']) {
            self.out.pop();
        }
        if !self.out.is_empty() && !self.out.ends_with('\n') {
            self.out.push('\n');
        }
    }

    fn finish_table(&mut self) {
        let Some(rows) = self.table.take() else { return };
        let rows: Vec<Vec<String>> = rows.into_iter().filter(|r| !r.is_empty()).collect();
        if rows.is_empty() {
            return;
        }
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        self.block();
        let row_text = |r: &Vec<String>| {
            let mut cells: Vec<String> = r.iter().map(|c| c.trim().replace('\n', " ")).collect();
            cells.resize(width, String::new());
            format!("| {} |\n", cells.join(" | "))
        };
        self.out.push_str(&row_text(&rows[0]));
        self.out.push_str(&format!("|{}\n", " --- |".repeat(width)));
        for r in &rows[1..] {
            self.out.push_str(&row_text(r));
        }
        self.out.push('\n');
        self.head_rows = 0;
    }
}

/// A web page as Markdown: headings, paragraphs, lists, links, pictures, emphasis, code,
/// quotes and tables. Scripts, styles and the head of the page are left out.
pub fn html_to_markdown(html: &str) -> String {
    let mut md = Md { out: String::new(), lists: Vec::new(), pre: 0, quote: 0, links: Vec::new(), table: None, cell: None, head_rows: 0 };
    for token in tokens(html) {
        match token {
            Token::Text(t) => {
                let words = md_words(&t, md.pre > 0);
                if words.trim().is_empty() && md.pre == 0 {
                    if !words.is_empty() && !md.sink().is_empty() && !md.sink().ends_with([' ', '\n']) {
                        md.sink().push(' ');
                    }
                    continue;
                }
                md.push(&words);
            }
            Token::Open { name, attrs } => match name.as_str() {
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    md.block();
                    let level = name[1..].parse::<usize>().unwrap_or(1);
                    md.push(&format!("{} ", "#".repeat(level)));
                }
                "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "nav" | "aside" | "figure" | "figcaption" | "dl" | "address" => md.block(),
                "dt" | "dd" => md.line(),
                "br" => {
                    if md.cell.is_some() {
                        md.sink().push(' ');
                    } else {
                        md.out.push_str("\\\n");
                    }
                }
                "hr" => {
                    md.block();
                    md.out.push_str("---\n\n");
                }
                "ul" | "ol" => {
                    if md.lists.is_empty() {
                        md.block();
                    } else {
                        md.line();
                    }
                    let start = attr(&attrs, "start").and_then(|s| s.parse().ok()).unwrap_or(1);
                    md.lists.push(if name == "ol" { Some(start) } else { None });
                }
                "li" => {
                    md.line();
                    let depth = md.lists.len().saturating_sub(1);
                    let marker = match md.lists.last_mut() {
                        Some(Some(n)) => {
                            let m = format!("{n}. ");
                            *n += 1;
                            m
                        }
                        _ => "- ".to_string(),
                    };
                    // Written as it is: the indent says how deep the list is.
                    if md.cell.is_none() {
                        md.out.push_str(&"> ".repeat(md.quote as usize));
                        md.out.push_str(&format!("{}{marker}", "   ".repeat(depth)));
                    } else {
                        md.push(&marker);
                    }
                }
                "strong" | "b" => md.push("**"),
                "em" | "i" => md.push("*"),
                "del" | "s" | "strike" => md.push("~~"),
                "code" if md.pre == 0 => md.push("`"),
                "pre" => {
                    md.block();
                    md.out.push_str("```\n");
                    md.pre += 1;
                }
                "blockquote" => {
                    md.block();
                    md.quote += 1;
                }
                "a" => {
                    let href = attr(&attrs, "href").filter(|h| !h.trim().is_empty() && !h.trim_start().to_ascii_lowercase().starts_with("javascript:")).map(str::to_string);
                    if href.is_some() {
                        md.push("[");
                    }
                    md.links.push(href);
                }
                "img" => {
                    if let Some(src) = attr(&attrs, "src").filter(|s| !s.trim().is_empty()) {
                        let alt = md_words(attr(&attrs, "alt").unwrap_or(""), false);
                        md.push(&format!("![{}]({})", alt.trim(), src.replace(' ', "%20")));
                    }
                }
                "table" => {
                    md.block();
                    md.table = Some(Vec::new());
                }
                "tr" => {
                    if let Some(t) = &mut md.table {
                        t.push(Vec::new());
                    }
                }
                "td" | "th" => {
                    if md.table.is_some() {
                        md.cell = Some(String::new());
                    }
                }
                _ => {}
            },
            Token::Close(name) => match name.as_str() {
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "nav" | "aside" | "figure" | "figcaption" | "dl" | "address" => md.block(),
                "dt" | "dd" => md.line(),
                "ul" | "ol" => {
                    md.lists.pop();
                    if md.lists.is_empty() {
                        md.block();
                    } else {
                        md.line();
                    }
                }
                "li" => md.line(),
                "strong" | "b" => md.push("**"),
                "em" | "i" => md.push("*"),
                "del" | "s" | "strike" => md.push("~~"),
                "code" if md.pre == 0 => md.push("`"),
                "pre" => {
                    md.pre = md.pre.saturating_sub(1);
                    md.line();
                    md.out.push_str("```\n\n");
                }
                "blockquote" => {
                    md.block();
                    md.quote = md.quote.saturating_sub(1);
                }
                "a" => {
                    if let Some(Some(href)) = md.links.pop() {
                        md.push(&format!("]({})", href.replace(' ', "%20")));
                    }
                }
                "td" | "th" => {
                    if let (Some(c), Some(t)) = (md.cell.take(), &mut md.table) {
                        if let Some(row) = t.last_mut() {
                            row.push(c);
                        }
                    }
                }
                "table" => md.finish_table(),
                _ => {}
            },
        }
    }
    md.finish_table();
    let mut text = md.out.trim().to_string();
    // No more than one empty line in a row.
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    text.push('\n');
    text
}

// ---------- The entry ----------

fn note_saved(path: std::path::PathBuf, note: &str) -> Outcome {
    Outcome { outputs: vec![path], note: Some(note.to_string()), ..Default::default() }
}

fn pages(n: usize) -> String {
    if n == 1 { "1 page".into() } else { format!("{n} pages") }
}

/// Markdown laid out as a PDF next to `input`.
fn markdown_pdf(input: &Path, md: &str, ctx: &Ctx) -> Res<Outcome> {
    if md.trim().is_empty() {
        return fail("There are no words in this file.");
    }
    let (mut doc, n) = markdown::layout(md, input.parent(), ctx)?;
    ctx.tick(0.9, "Saving")?;
    let path = pdf::save(&mut doc, &ctx.dir_for(input), &naming::stem(input))?;
    Ok(note_saved(path, &pages(n)))
}

/// Change a file of words into another kind: `to` is one of pdf, md, html, txt.
pub fn convert(input: &Path, to: &str, ctx: &Ctx) -> Res<Outcome> {
    let Some(kind) = kind_of(input) else { return fail("I cannot read the words in this file.") };
    if !targets_for(kind).iter().any(|(v, _)| *v == to) {
        return fail("I cannot make that from this file.");
    }
    ctx.tick(0.05, "Reading")?;
    let dir = ctx.dir_for(input);
    let stem = naming::stem(input);
    let save = |text: &str, ext: &str, note: &str| -> Res<Outcome> {
        ctx.tick(0.85, "Saving")?;
        Ok(note_saved(write_new(&dir, &stem, ext, text.as_bytes())?, note))
    };
    match (kind, to) {
        (DocKind::Docx, "pdf") => office::to_pdf(input, ctx),
        (DocKind::Docx, "txt") => office_docx::docx_to_text(input, ctx),
        (DocKind::Docx, "md") => office_docx::docx_to_markdown(input, ctx),
        (DocKind::Docx, "html") => office_docx::docx_to_html(input, ctx),
        (DocKind::Markdown, "pdf") => markdown::to_pdf(input, ctx),
        (DocKind::Markdown, "html") => markdown::to_html(input, ctx),
        (DocKind::Markdown, "txt") => {
            let text = markdown_to_text(&read(input)?);
            save(&text, "txt", "Plain text saved")
        }
        (DocKind::Text, _) => {
            let text = read(input)?;
            if text.trim().is_empty() {
                return fail("There are no words in this file.");
            }
            let md = text_to_markdown(&text);
            match to {
                "md" => save(&md, "md", "Markdown saved"),
                "html" => save(&markdown::page(&md, &stem), "html", "Web page saved"),
                _ => markdown_pdf(input, &md, ctx),
            }
        }
        (DocKind::Html, _) => {
            let md = html_to_markdown(&read(input)?);
            ctx.tick(0.3, "Reading the page")?;
            match to {
                "md" => save(&md, "md", "Markdown saved"),
                "txt" => save(&markdown_to_text(&md), "txt", "Plain text saved"),
                _ => markdown_pdf(input, &md, ctx),
            }
        }
        _ => Err(Fail::Msg("I cannot make that from this file.".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::TempDir;
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn run(input: &Path, to: &str) -> Res<Outcome> {
        let cancel = AtomicBool::new(false);
        let progress = |_: f32, _: &str| {};
        convert(input, to, &Ctx { cancel: &cancel, progress: &progress, out_dir: None })
    }

    fn pdf_words(path: &Path) -> String {
        let doc = lopdf::Document::load(path).unwrap();
        let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
        doc.extract_text(&pages).unwrap()
    }

    #[test]
    fn kinds_are_told_apart() {
        let p = Path::new;
        assert_eq!(sniff(p("a.txt"), b"hello"), Some(DocKind::Text));
        assert_eq!(sniff(p("a.md"), b"# Hi"), Some(DocKind::Markdown));
        assert_eq!(sniff(p("a.txt"), b"<!DOCTYPE html><html></html>"), Some(DocKind::Html));
        assert_eq!(sniff(p("a"), b"  <html lang=en>"), Some(DocKind::Html));
        assert_eq!(sniff(p("a.htm"), b"<p>hi</p>"), Some(DocKind::Html));
        assert_eq!(sniff(p("a.xhtml"), b"<?xml version=\"1.0\"?>\n<html xmlns=\"x\"></html>"), Some(DocKind::Html));
        assert_eq!(sniff(p("a.bin"), b"\0\x01"), None);
        for k in [DocKind::Text, DocKind::Markdown, DocKind::Html, DocKind::Docx] {
            assert!(targets_for(k).iter().all(|(v, l)| !v.is_empty() && l.len() <= 12));
        }
    }

    #[test]
    fn plain_text_keeps_its_words_as_markdown() {
        let text = "# not a heading\n1. not a list\n- nor this\nstars *here* and _there_\n    indented\n\nSecond part";
        let md = text_to_markdown(text);
        // Read back as Markdown, the words are the same as before.
        let back = markdown_to_text(&md);
        assert_eq!(back.replace('\u{a0}', " "), "# not a heading\n1. not a list\n- nor this\nstars *here* and _there_\n    indented\n\nSecond part\n");
    }

    #[test]
    fn markdown_loses_its_marks() {
        let md = "# Plan\n\nPack **light**, see [the map](https://example.com).\n\n- Tent\n- Stove\n  1. Gas\n\n| Day | Place |\n| --- | --- |\n| Mon | Lake |\n\n```\ncode here\n```\n";
        assert_eq!(markdown_to_text(md), "Plan\n\nPack light, see the map (https://example.com).\n\n- Tent\n- Stove\n  1. Gas\n\nDay\tPlace\nMon\tLake\n\ncode here\n");
    }

    #[test]
    fn web_pages_become_markdown() {
        let html = r#"<!doctype html><html><head><title>T</title><style>p{color:red}</style><script>alert("x")</script></head>
<body><h1>Trip &amp; plan</h1><p>Pack <b>light</b> and <em>early</em>.<br>See the <a href="https://example.com/a b">map</a>.</p>
<ul><li>Tent</li><li>Stove<ol><li>Gas</li></ol></li></ul>
<blockquote><p>Leave no trace.</p></blockquote>
<pre><code>echo  hi
done</code></pre>
<table><tr><th>Day</th><th>Place</th></tr><tr><td>Mon</td><td>Lake</td></tr></table>
<p><img src="pic.png" alt="A lake"> <code>x*y</code> 2 &lt; 3</p><!-- gone --></body></html>"#;
        let md = html_to_markdown(html);
        assert!(!md.contains("alert") && !md.contains("color") && !md.contains("gone"), "{md}");
        assert!(md.starts_with("# Trip & plan\n\nPack **light** and *early*.\\\nSee the [map](https://example.com/a%20b).\n\n"), "{md}");
        assert!(md.contains("- Tent\n- Stove\n   1. Gas\n"), "{md}");
        assert!(md.contains("> Leave no trace."), "{md}");
        assert!(md.contains("```\necho  hi\ndone\n```"), "{md}");
        assert!(md.contains("| Day | Place |\n| --- | --- |\n| Mon | Lake |"), "{md}");
        assert!(md.contains("![A lake](pic.png)") && md.contains("2 \\< 3"), "{md}");
        // And the words come through to plain text.
        let text = markdown_to_text(&md);
        assert!(text.contains("Trip & plan") && text.contains("Pack light and early.\nSee the map (https://example.com/a%20b).") && text.contains("Mon\tLake"), "{text}");
    }

    #[test]
    fn files_change_kind() {
        let dir = TempDir::new("docs");
        let txt = dir.path("note.txt");
        std::fs::write(&txt, "Shopping list\n\nMilk *fresh*\nBread").unwrap();
        let md = run(&txt, "md").unwrap().outputs.remove(0);
        assert_eq!(std::fs::read_to_string(&md).unwrap(), "Shopping list\n\nMilk \\*fresh\\*\\\nBread\n");
        let html = run(&txt, "html").unwrap().outputs.remove(0);
        let page = std::fs::read_to_string(&html).unwrap();
        assert!(page.contains("<p>Milk *fresh*<br />\nBread</p>"), "{page}");
        let pdf = run(&txt, "pdf").unwrap();
        assert_eq!(pdf.note.as_deref(), Some("1 page"));
        assert!(pdf_words(&pdf.outputs[0]).contains("Bread"));

        let back = run(&md, "txt").unwrap().outputs.remove(0);
        assert_eq!(back.file_name().unwrap(), "note-1.txt");
        assert_eq!(std::fs::read_to_string(&back).unwrap(), "Shopping list\n\nMilk *fresh*\nBread\n");

        let page = dir.path("page.html");
        std::fs::write(&page, "<html><body><h2>Hello</h2><p>World <i>wide</i></p></body></html>").unwrap();
        assert_eq!(std::fs::read_to_string(run(&page, "md").unwrap().outputs.remove(0)).unwrap(), "## Hello\n\nWorld *wide*\n");
        assert_eq!(std::fs::read_to_string(run(&page, "txt").unwrap().outputs.remove(0)).unwrap(), "Hello\n\nWorld wide\n");
        assert!(pdf_words(&run(&page, "pdf").unwrap().outputs[0]).contains("Hello"));

        // Nothing to do and things that make no sense say so.
        let empty = dir.path("empty.txt");
        std::fs::write(&empty, "  \n").unwrap();
        assert!(matches!(run(&empty, "pdf"), Err(Fail::Msg(_))));
        assert!(matches!(run(&txt, "txt"), Err(Fail::Msg(_))));
    }
}
