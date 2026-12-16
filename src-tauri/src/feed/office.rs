//! Office documents: Word, PowerPoint and Excel files turned into PDFs on this computer, and
//! Word files turned into text, Markdown or a web page. Nothing is uploaded.
//!
//! The built in converter needs nothing installed. It opens the file (a zip of XML), reads the
//! words, styles, tables, pictures and page breaks, and lays them out again with `paper`. The
//! result follows the document closely but is not an exact copy.
//!
//! - `office_docx`: Word (.docx) to PDF, text, Markdown and HTML.
//! - `office_pptx`: PowerPoint (.pptx) to PDF, one page per slide.
//! - `office_xlsx`: Excel (.xlsx, .xls, .ods) to PDF, every sheet as a table.
//! - `office_exact`: an exact copy through Microsoft Office or LibreOffice, when one is there.
//!
//! Old binary files (.doc, .ppt) and RTF, ODT and ODP only go through the exact way.

// The coordinator wires these into the actions list; until then only the tests reach them.
#![cfg_attr(not(test), allow(dead_code))]

use super::images;
use super::paper::{Face, Paper, Rgb, Seg};
use super::{Ctx, Outcome, Res, fail};
use image::DynamicImage;
use quick_xml::events::Event;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::office_docx::docx_to_pdf;
use super::office_exact::{exact_available_for, exact_pdf};
use super::office_pptx::pptx_to_pdf;
use super::office_xlsx::xlsx_to_pdf;

/// The kind of an office file, decided by what is inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OfficeKind {
    Docx,
    Pptx,
    Xlsx,
    /// OpenDocument text (LibreOffice Writer).
    Odt,
    /// OpenDocument spreadsheet (LibreOffice Calc).
    Ods,
    /// OpenDocument presentation (LibreOffice Impress).
    Odp,
    /// Old binary Word file.
    Doc,
    /// Old binary Excel file.
    Xls,
    /// Old binary PowerPoint file.
    Ppt,
    Rtf,
}

impl OfficeKind {
    /// The built in converter can make a PDF of it, with nothing installed.
    pub fn built_in(self) -> bool {
        matches!(self, OfficeKind::Docx | OfficeKind::Pptx | OfficeKind::Xlsx | OfficeKind::Xls | OfficeKind::Ods)
    }

    /// Words (Word, RTF, ODT), slides (PowerPoint, ODP) or tables (Excel, ODS).
    pub fn family(self) -> Family {
        match self {
            OfficeKind::Docx | OfficeKind::Doc | OfficeKind::Odt | OfficeKind::Rtf => Family::Words,
            OfficeKind::Pptx | OfficeKind::Ppt | OfficeKind::Odp => Family::Slides,
            OfficeKind::Xlsx | OfficeKind::Xls | OfficeKind::Ods => Family::Tables,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    Words,
    Slides,
    Tables,
}

// ---------- What kind of file is this ----------

const OLE_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// Decide what office file this is by what is inside, not by its name.
pub fn sniff_office(path: &Path) -> Option<OfficeKind> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 8];
    let n = file.read(&mut head).ok()?;
    let head = &head[..n];
    if head.starts_with(b"PK") {
        return sniff_zip(path);
    }
    if head == OLE_MAGIC {
        return match ole_names(path) {
            Some(names) => kind_from_ole_names(&names),
            None => kind_from_extension(path),
        };
    }
    if head.starts_with(b"{\\rtf") {
        return Some(OfficeKind::Rtf);
    }
    None
}

fn sniff_zip(path: &Path) -> Option<OfficeKind> {
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(path).ok()?)).ok()?;
    if zip.index_for_name("word/document.xml").is_some() {
        return Some(OfficeKind::Docx);
    }
    if zip.index_for_name("ppt/presentation.xml").is_some() {
        return Some(OfficeKind::Pptx);
    }
    if zip.index_for_name("xl/workbook.xml").is_some() || zip.index_for_name("xl/workbook.bin").is_some() {
        return Some(OfficeKind::Xlsx);
    }
    // Some writers use another case or a leading slash: look through the names once.
    let names: Vec<String> = zip.file_names().filter_map(|n| n.ok().map(|n| n.trim_start_matches('/').to_lowercase())).collect();
    for name in &names {
        match name.as_str() {
            "word/document.xml" => return Some(OfficeKind::Docx),
            "ppt/presentation.xml" => return Some(OfficeKind::Pptx),
            "xl/workbook.xml" => return Some(OfficeKind::Xlsx),
            _ => {}
        }
    }
    let mut mime = String::new();
    if let Ok(mut f) = zip.by_name("mimetype") {
        let _ = (&mut f).take(200).read_to_string(&mut mime);
    }
    let mime = mime.trim();
    if mime.starts_with("application/vnd.oasis.opendocument.text") {
        Some(OfficeKind::Odt)
    } else if mime.starts_with("application/vnd.oasis.opendocument.spreadsheet") {
        Some(OfficeKind::Ods)
    } else if mime.starts_with("application/vnd.oasis.opendocument.presentation") {
        Some(OfficeKind::Odp)
    } else {
        None
    }
}

fn kind_from_ole_names(names: &[String]) -> Option<OfficeKind> {
    let has = |n: &str| names.iter().any(|x| x.eq_ignore_ascii_case(n));
    if has("WordDocument") {
        Some(OfficeKind::Doc)
    } else if has("Workbook") || has("Book") {
        Some(OfficeKind::Xls)
    } else if has("PowerPoint Document") {
        Some(OfficeKind::Ppt)
    } else {
        None
    }
}

fn kind_from_extension(path: &Path) -> Option<OfficeKind> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    match ext.as_str() {
        "doc" | "dot" => Some(OfficeKind::Doc),
        "xls" | "xlt" => Some(OfficeKind::Xls),
        "ppt" | "pps" | "pot" => Some(OfficeKind::Ppt),
        _ => None,
    }
}

/// An office file saved with a password: a compound file holding an encrypted package.
fn is_locked(path: &Path) -> bool {
    let mut head = [0u8; 8];
    let ok = std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok();
    ok && head == OLE_MAGIC && ole_names(path).map(|n| n.iter().any(|x| x == "EncryptedPackage")).unwrap_or(false)
}

/// The names of the streams and storages in a compound file (the old Office format).
/// Reads the header, the sectors of the allocation table that are needed, and the directory.
fn ole_names(path: &Path) -> Option<Vec<String>> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut header = [0u8; 512];
    f.read_exact(&mut header).ok()?;
    if header[..8] != OLE_MAGIC {
        return None;
    }
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let shift = u16::from_le_bytes([header[0x1E], header[0x1F]]);
    if !(7..=16).contains(&shift) {
        return None;
    }
    let size = 1usize << shift;
    let difat: Vec<u32> = (0..109).map(|i| u32_at(&header, 0x4C + i * 4)).collect();
    let per_fat = size / 4;
    let offset = |sector: u32| -> u64 { (sector as u64 + 1) * size as u64 };
    let read_sector = |f: &mut std::fs::File, sector: u32| -> Option<Vec<u8>> {
        let at = offset(sector);
        if at + size as u64 > len {
            return None;
        }
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut buf = vec![0u8; size];
        f.read_exact(&mut buf).ok()?;
        Some(buf)
    };
    let mut fat_cache: HashMap<usize, Vec<u8>> = HashMap::new();
    let mut names = Vec::new();
    let mut sector = u32_at(&header, 0x30);
    let mut seen = 0;
    while sector < 0xFFFF_FFFA && seen < 256 {
        seen += 1;
        let dir = read_sector(&mut f, sector)?;
        for entry in dir.chunks(128) {
            let name_len = u16::from_le_bytes([entry[0x40], entry[0x41]]) as usize;
            if name_len < 2 || name_len > 64 || entry[0x42] == 0 {
                continue;
            }
            let units: Vec<u16> = entry[..name_len - 2].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            names.push(String::from_utf16_lossy(&units));
        }
        // The next directory sector, from the allocation table.
        let fat_index = sector as usize / per_fat;
        let fat_sector = *difat.get(fat_index)?;
        if fat_sector >= 0xFFFF_FFFA {
            break;
        }
        if !fat_cache.contains_key(&fat_index) {
            let s = read_sector(&mut f, fat_sector)?;
            fat_cache.insert(fat_index, s);
        }
        let fat = &fat_cache[&fat_index];
        sector = u32_at(fat, (sector as usize % per_fat) * 4);
    }
    Some(names)
}

// ---------- One way in for every kind ----------

/// The plain message for a file the built in converter cannot read and that needs Office or
/// LibreOffice, when neither is on this computer.
pub fn needs_exact_message(kind: OfficeKind) -> &'static str {
    match kind {
        OfficeKind::Doc => "This is an old Word file. Save it as .docx first, or install LibreOffice (free) and I can turn it into a PDF on this computer.",
        OfficeKind::Ppt => "This is an old PowerPoint file. Save it as .pptx first, or install LibreOffice (free) and I can turn it into a PDF on this computer.",
        OfficeKind::Rtf => "This is a Rich Text file. Save it as .docx first, or install LibreOffice (free) and I can turn it into a PDF on this computer.",
        OfficeKind::Odt => "This is an OpenDocument text file. Save it as .docx first, or install LibreOffice (free) and I can turn it into a PDF on this computer.",
        OfficeKind::Odp => "This is an OpenDocument presentation. Save it as .pptx first, or install LibreOffice (free) and I can turn it into a PDF on this computer.",
        _ => "I cannot read this file. Install LibreOffice (free) and I can turn it into a PDF on this computer.",
    }
}

/// Any office file to PDF: the built in converter when it can read the file, otherwise
/// Microsoft Office or LibreOffice when one is there.
pub fn to_pdf(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    let Some(kind) = sniff_office(input) else {
        if is_locked(input) {
            return fail(LOCKED);
        }
        return fail("This does not look like a Word, PowerPoint or Excel file.");
    };
    match kind {
        OfficeKind::Docx => docx_to_pdf(input, ctx),
        OfficeKind::Pptx => pptx_to_pdf(input, ctx),
        OfficeKind::Xlsx | OfficeKind::Xls | OfficeKind::Ods => xlsx_to_pdf(input, ctx),
        _ => {
            if exact_available_for(kind).is_some() {
                exact_pdf(input, ctx)
            } else {
                fail(needs_exact_message(kind))
            }
        }
    }
}

pub(crate) const LOCKED: &str = "This file is locked with a password. Open it, remove the password, save it, and try again.";

// ---------- The zip inside ----------

/// Refuse parts bigger than this once unpacked (a guard against zip bombs).
const MAX_PART: u64 = 200 * 1024 * 1024;
/// Refuse office files bigger than this.
pub(crate) const MAX_FILE: u64 = 500 * 1024 * 1024;

/// An office file opened as a zip of parts.
pub(crate) struct Package {
    zip: zip::ZipArchive<std::io::BufReader<std::fs::File>>,
    /// Lower case name to the name in the zip, for writers that use another case.
    names: HashMap<String, String>,
}

impl Package {
    pub fn open(path: &Path, what: &str) -> Res<Self> {
        let len = std::fs::metadata(path)?.len();
        if len > MAX_FILE {
            return fail("That file is bigger than 500 MB. That is too much for me.");
        }
        let file = std::fs::File::open(path)?;
        let zip = match zip::ZipArchive::new(std::io::BufReader::new(file)) {
            Ok(z) => z,
            Err(_) => {
                if is_locked(path) {
                    return fail(LOCKED);
                }
                return fail(format!("I could not open this {what} file. It may be damaged."));
            }
        };
        let names = zip.file_names().filter_map(|n| n.ok()).map(|n| (n.trim_start_matches('/').to_lowercase(), n.to_string())).collect();
        Ok(Self { zip, names })
    }

    /// The bytes of a part, such as "word/document.xml". `None` when it is not there.
    pub fn bytes(&mut self, name: &str) -> Option<Vec<u8>> {
        let name = name.trim_start_matches('/');
        let real = self.names.get(&name.to_lowercase())?.clone();
        let mut f = self.zip.by_name(&real).ok()?;
        if f.size() > MAX_PART {
            return None;
        }
        let mut out = Vec::with_capacity(f.size() as usize);
        (&mut f).take(MAX_PART).read_to_end(&mut out).ok()?;
        Some(out)
    }

    pub fn has(&self, name: &str) -> bool {
        self.names.contains_key(&name.trim_start_matches('/').to_lowercase())
    }

    pub fn xml(&mut self, name: &str) -> Option<Node> {
        parse_xml(&self.bytes(name)?)
    }

    /// The relationships of a part: id to target, with the target as a full part name (or the
    /// address itself for links that point outside).
    pub fn rels(&mut self, part: &str) -> Rels {
        let (dir, file) = match part.rfind('/') {
            Some(i) => (&part[..i], &part[i + 1..]),
            None => ("", part),
        };
        let rels_name = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
        let mut out = Rels::default();
        let Some(root) = self.xml(&rels_name) else { return out };
        for r in root.all("Relationship") {
            let (Some(id), Some(target)) = (r.attr("Id"), r.attr("Target")) else { continue };
            let external = r.attr("TargetMode").map(|m| m.eq_ignore_ascii_case("External")).unwrap_or(false);
            let target = if external { target.to_string() } else { resolve(dir, target) };
            out.map.insert(id.to_string(), Rel { target, kind: r.attr("Type").unwrap_or("").rsplit('/').next().unwrap_or("").to_string(), external });
        }
        out
    }
}

#[derive(Default, Clone)]
pub(crate) struct Rels {
    pub map: HashMap<String, Rel>,
}

#[derive(Clone)]
pub(crate) struct Rel {
    pub target: String,
    /// The last word of the type, such as "image", "slideLayout" or "hyperlink".
    pub kind: String,
    pub external: bool,
}

impl Rels {
    pub fn target(&self, id: &str) -> Option<&str> {
        self.map.get(id).map(|r| r.target.as_str())
    }
    /// The first target of a kind, such as the layout of a slide.
    pub fn of_kind(&self, kind: &str) -> Option<&str> {
        let mut found: Vec<(&String, &Rel)> = self.map.iter().filter(|(_, r)| r.kind == kind).collect();
        found.sort_by(|a, b| a.0.cmp(b.0));
        found.first().map(|(_, r)| r.target.as_str())
    }
}

/// A target such as "../media/image1.png" seen from the folder "ppt/slides".
pub(crate) fn resolve(dir: &str, target: &str) -> String {
    let target = target.replace('\\', "/");
    let mut parts: Vec<&str> = if target.starts_with('/') { Vec::new() } else { dir.split('/').filter(|s| !s.is_empty()).collect() };
    for p in target.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

// ---------- A small XML tree ----------

/// One XML element. Names are kept without their prefix ("w:p" is "p").
#[derive(Debug, Default, Clone)]
pub(crate) struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub kids: Vec<Kid>,
}

#[derive(Debug, Clone)]
pub(crate) enum Kid {
    El(Node),
    Text(String),
}

fn local(name: &str) -> String {
    match name.rfind(':') {
        Some(i) => name[i + 1..].to_string(),
        None => name.to_string(),
    }
}

/// Deeper elements than this are left out (they only come from broken or hostile files).
const MAX_DEPTH: usize = 200;

pub(crate) fn parse_xml(bytes: &[u8]) -> Option<Node> {
    let text: String = if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let le = bytes[0] == 0xFF;
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)).into_owned()
    };
    let mut reader = quick_xml::Reader::from_str(&text);
    reader.config_mut().check_end_names = false;
    let mut stack: Vec<Node> = vec![Node { name: "#root".into(), ..Default::default() }];
    let mut skipped = 0usize;
    let start = |e: &quick_xml::events::BytesStart| Node {
        name: local(e.name().as_ref()),
        attrs: e.attributes().filter_map(|a| a.ok()).map(|a| (local(a.key.as_ref()), unescape(&a.value))).collect(),
        kids: Vec::new(),
    };
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if stack.len() > MAX_DEPTH || skipped > 0 {
                    skipped += 1;
                } else {
                    stack.push(start(&e));
                }
            }
            Ok(Event::Empty(e)) => {
                if stack.len() <= MAX_DEPTH && skipped == 0 {
                    let node = start(&e);
                    stack.last_mut()?.kids.push(Kid::El(node));
                }
            }
            Ok(Event::End(_)) => {
                if skipped > 0 {
                    skipped -= 1;
                } else if stack.len() > 1 {
                    let node = stack.pop()?;
                    stack.last_mut()?.kids.push(Kid::El(node));
                }
            }
            Ok(Event::Text(t)) => {
                if skipped == 0 {
                    push_text(stack.last_mut()?, &t.xml10_content());
                }
            }
            Ok(Event::CData(t)) => {
                if skipped == 0 {
                    push_text(stack.last_mut()?, &t.xml10_content());
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if skipped == 0 {
                    let s = match r.resolve_char_ref() {
                        Ok(Some(c)) => c.to_string(),
                        _ => match &*r {
                            "amp" => "&".into(),
                            "lt" => "<".into(),
                            "gt" => ">".into(),
                            "quot" => "\"".into(),
                            "apos" => "'".into(),
                            _ => String::new(),
                        },
                    };
                    push_text(stack.last_mut()?, &s);
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    // Close anything left open by a cut off file.
    while stack.len() > 1 {
        let node = stack.pop()?;
        stack.last_mut()?.kids.push(Kid::El(node));
    }
    let root = stack.pop()?;
    root.kids.into_iter().find_map(|k| match k {
        Kid::El(n) => Some(n),
        Kid::Text(_) => None,
    })
}

fn push_text(node: &mut Node, s: &str) {
    if s.is_empty() {
        return;
    }
    // Space between elements means nothing, except inside the elements that hold text.
    if s.trim().is_empty() && !matches!(node.name.as_str(), "t" | "instrText" | "delText" | "v" | "is" | "s") {
        return;
    }
    if let Some(Kid::Text(last)) = node.kids.last_mut() {
        last.push_str(s);
    } else {
        node.kids.push(Kid::Text(s.to_string()));
    }
}

fn unescape(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find(';') {
            Some(j) if j <= 10 => {
                let name = &after[..j];
                let c = match name {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    n if n.starts_with("#x") || n.starts_with("#X") => u32::from_str_radix(&n[2..], 16).ok().and_then(char::from_u32),
                    n if n.starts_with('#') => n[1..].parse().ok().and_then(char::from_u32),
                    _ => None,
                };
                match c {
                    Some(c) => out.push(c),
                    None => {
                        out.push('&');
                        out.push_str(name);
                        out.push(';');
                    }
                }
                rest = &after[j + 1..];
            }
            _ => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

impl Node {
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
    pub fn attr_f(&self, key: &str) -> Option<f32> {
        self.attr(key).and_then(|v| v.trim().parse::<f32>().ok())
    }
    pub fn elems(&self) -> impl Iterator<Item = &Node> {
        self.kids.iter().filter_map(|k| match k {
            Kid::El(n) => Some(n),
            Kid::Text(_) => None,
        })
    }
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.elems().find(|n| n.name == name)
    }
    pub fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.elems().filter(move |n| n.name == name)
    }
    /// A path of children, such as `["spPr", "xfrm", "off"]`.
    pub fn at(&self, path: &[&str]) -> Option<&Node> {
        let mut n = self;
        for p in path {
            n = n.child(p)?;
        }
        Some(n)
    }
    /// The first element with this name at any depth below.
    pub fn find(&self, name: &str) -> Option<&Node> {
        for k in self.elems() {
            if k.name == name {
                return Some(k);
            }
            if let Some(f) = k.find(name) {
                return Some(f);
            }
        }
        None
    }
    /// Every element with this name at any depth below, in order.
    pub fn all(&self, name: &str) -> Vec<&Node> {
        let mut out = Vec::new();
        fn walk<'a>(n: &'a Node, name: &str, out: &mut Vec<&'a Node>) {
            for k in n.elems() {
                if k.name == name {
                    out.push(k);
                }
                walk(k, name, out);
            }
        }
        walk(self, name, &mut out);
        out
    }
    /// All the text inside, joined.
    pub fn text(&self) -> String {
        let mut s = String::new();
        fn walk(n: &Node, s: &mut String) {
            for k in &n.kids {
                match k {
                    Kid::Text(t) => s.push_str(t),
                    Kid::El(e) => walk(e, s),
                }
            }
        }
        walk(self, &mut s);
        s
    }
    /// The `val` attribute of a child, which is how Word stores most settings.
    pub fn val(&self, child: &str) -> Option<&str> {
        self.child(child).and_then(|c| c.attr("val"))
    }
}

/// A switch such as `<w:b/>` or `<w:b w:val="0"/>`.
pub(crate) fn on_off(node: &Node) -> bool {
    !matches!(node.attr("val"), Some("0" | "false" | "off" | "none"))
}

// ---------- Units and colours ----------

/// EMU (English Metric Units, 12700 to the point) to points.
pub(crate) fn emu(v: f32) -> f32 {
    v / 12700.0
}

pub(crate) fn hex(s: &str) -> Option<Rgb> {
    super::paper::hex_rgb(s)
}

pub(crate) fn to_hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", (c[0] * 255.0).round() as u8, (c[1] * 255.0).round() as u8, (c[2] * 255.0).round() as u8)
}

/// The fonts this computer may have for a family a document asks for, as (regular, bold,
/// italic) file names. Only families that look close enough to matter.
pub(crate) fn family_files(family: &str) -> Option<[&'static [&'static str]; 3]> {
    let f = family.trim().to_lowercase();
    Some(match f.as_str() {
        "calibri" | "calibri light" => [&["calibri.ttf"], &["calibrib.ttf"], &["calibrii.ttf"]],
        "arial" | "helvetica" => [&["arial.ttf", "Arial.ttf"], &["arialbd.ttf", "Arial Bold.ttf"], &["ariali.ttf", "Arial Italic.ttf"]],
        "times new roman" | "times" => [&["times.ttf", "Times New Roman.ttf"], &["timesbd.ttf", "Times New Roman Bold.ttf"], &["timesi.ttf", "Times New Roman Italic.ttf"]],
        "georgia" => [&["georgia.ttf", "Georgia.ttf"], &["georgiab.ttf", "Georgia Bold.ttf"], &["georgiai.ttf", "Georgia Italic.ttf"]],
        "verdana" => [&["verdana.ttf", "Verdana.ttf"], &["verdanab.ttf", "Verdana Bold.ttf"], &["verdanai.ttf", "Verdana Italic.ttf"]],
        "tahoma" => [&["tahoma.ttf", "Tahoma.ttf"], &["tahomabd.ttf", "Tahoma Bold.ttf"], &["tahoma.ttf", "Tahoma.ttf"]],
        "trebuchet ms" => [&["trebuc.ttf", "Trebuchet MS.ttf"], &["trebucbd.ttf", "Trebuchet MS Bold.ttf"], &["trebucit.ttf", "Trebuchet MS Italic.ttf"]],
        "cambria" => [&["cambria.ttc"], &["cambriab.ttf"], &["cambriai.ttf"]],
        "century gothic" => [&["GOTHIC.TTF", "gothic.ttf"], &["GOTHICB.TTF", "gothicb.ttf"], &["GOTHICI.TTF", "gothici.ttf"]],
        "candara" => [&["Candara.ttf", "candara.ttf"], &["Candarab.ttf", "candarab.ttf"], &["Candarai.ttf", "candarai.ttf"]],
        "corbel" => [&["corbel.ttf"], &["corbelb.ttf"], &["corbeli.ttf"]],
        "constantia" => [&["constan.ttf"], &["constanb.ttf"], &["constani.ttf"]],
        "garamond" => [&["GARA.TTF", "gara.ttf"], &["GARABD.TTF", "garabd.ttf"], &["GARAIT.TTF", "garait.ttf"]],
        "book antiqua" => [&["BKANT.TTF", "bkant.ttf"], &["ANTQUAB.TTF", "antquab.ttf"], &["ANTQUAI.TTF", "antquai.ttf"]],
        "segoe ui" => [&["segoeui.ttf"], &["segoeuib.ttf"], &["segoeuii.ttf"]],
        _ => return None,
    })
}

/// A font book that uses the family the document is written in, when this computer has it.
pub(crate) fn font_book(family: Option<&str>) -> super::paper::FontBook {
    let mut book = super::paper::FontBook::new("F");
    if let Some(files) = family.and_then(family_files) {
        book.prefer(Face::Regular, files[0]);
        book.prefer(Face::Bold, files[1]);
        book.prefer(Face::Italic, files[2]);
    }
    book
}

/// Families that are drawn with the fixed width face.
pub(crate) fn is_mono(family: &str) -> bool {
    let f = family.to_lowercase();
    f.contains("courier") || f.contains("consolas") || f.contains("mono") || f.contains("menlo") || f.contains("lucida console") || f.contains("cascadia")
}

pub(crate) fn face_of(bold: bool, italic: bool, family: Option<&str>) -> Face {
    if family.map(is_mono).unwrap_or(false) {
        Face::Mono
    } else if bold {
        Face::Bold
    } else if italic {
        Face::Italic
    } else {
        Face::Regular
    }
}

// ---------- Pictures ----------

/// Pictures read from a package, decoded once and put into the PDF once.
#[derive(Default)]
pub(crate) struct Pictures {
    /// Part name to index.
    by_name: HashMap<String, usize>,
    list: Vec<Option<DynamicImage>>,
    /// Index to the picture's handle in the PDF.
    handles: HashMap<usize, usize>,
    /// Keep the bytes of each picture as they are, for Markdown and web pages.
    pub keep_raw: bool,
    raw: HashMap<usize, (Vec<u8>, String)>,
}

impl Pictures {
    /// Read a picture part. `None` when it cannot be shown (EMF, WMF, SVG or damaged).
    pub fn load(&mut self, pkg: &mut Package, part: &str) -> Option<usize> {
        if let Some(i) = self.by_name.get(part) {
            return self.list[*i].as_ref().map(|_| *i);
        }
        let bytes = pkg.bytes(part);
        let img = bytes.as_deref().and_then(decode_picture);
        let i = self.list.len();
        if let (true, Some(b), Some(_)) = (self.keep_raw, bytes, img.as_ref()) {
            let ext = part.rsplit('.').next().unwrap_or("png").to_lowercase();
            let ext = if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp") { ext } else { "png".into() };
            if ext != "png" || b.starts_with(b"\x89PNG") {
                self.raw.insert(i, (b, ext));
            }
        }
        self.list.push(img);
        self.by_name.insert(part.to_string(), i);
        self.list[i].as_ref().map(|_| i)
    }

    pub fn size(&self, id: usize) -> Option<(u32, u32)> {
        self.list.get(id)?.as_ref().map(|i| (i.width(), i.height()))
    }

    /// Cut a picture to a part of it (fractions from each side), as a new picture.
    pub fn cropped(&mut self, id: usize, l: f32, t: f32, r: f32, b: f32) -> Option<usize> {
        let img = self.list.get(id)?.as_ref()?;
        let (iw, ih) = (img.width(), img.height());
        if iw == 0 || ih == 0 {
            return None;
        }
        let x = ((l.clamp(0.0, 1.0) * iw as f32) as u32).min(iw - 1);
        let y = ((t.clamp(0.0, 1.0) * ih as f32) as u32).min(ih - 1);
        let cw = (((1.0 - l - r) * iw as f32) as u32).clamp(1, iw - x);
        let ch = (((1.0 - t - b) * ih as f32) as u32).clamp(1, ih - y);
        let cut = img.crop_imm(x, y, cw, ch);
        self.list.push(Some(cut));
        Some(self.list.len() - 1)
    }

    /// Draw a picture in the box given. The first drawing decides how many dots are kept.
    pub fn draw(&mut self, paper: &mut Paper, id: usize, x: f32, y: f32, w: f32, h: f32) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let handle = match self.handles.get(&id) {
            Some(h) => *h,
            None => {
                let Some(Some(img)) = self.list.get(id) else { return };
                // No need to keep more dots than print shows (about 200 to the inch).
                let long = ((w.max(h) / 72.0 * 200.0) as u32).max(64);
                let big = img.width().max(img.height());
                let small = if big > long {
                    let k = long as f32 / big as f32;
                    images::resize_to(img, ((img.width() as f32 * k) as u32).max(1), ((img.height() as f32 * k) as u32).max(1))
                } else {
                    None
                };
                let handle = paper.add_image(small.as_ref().unwrap_or(img));
                self.handles.insert(id, handle);
                handle
            }
        };
        paper.draw_image(handle, x, y, w, h);
    }

    /// Start a new PDF: pictures are put into it again when they are first drawn.
    pub fn new_pdf(&mut self) {
        self.handles.clear();
    }

    /// The picture's own bytes and file extension, when they were kept.
    pub fn raw(&self, id: usize) -> Option<(&[u8], &str)> {
        self.raw.get(&id).map(|(b, e)| (b.as_slice(), e.as_str()))
    }

    pub fn bytes_of_png(&self, id: usize) -> Option<Vec<u8>> {
        let img = self.list.get(id)?.as_ref()?;
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
        Some(out)
    }
}

pub(crate) fn decode_picture(bytes: &[u8]) -> Option<DynamicImage> {
    // Pictures with more dots than this are not worth the memory.
    let format = image::guess_format(bytes).ok()?;
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()
}

// ---------- Words on a line ----------

/// A stretch of text with one look, or an inline picture.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Span {
    pub text: String,
    pub face: Face,
    pub size: f32,
    pub color: Rgb,
    pub underline: bool,
    pub strike: bool,
    pub highlight: Option<Rgb>,
    /// Raised (superscript) or lowered (subscript) text: how far up, in points.
    pub rise: f32,
    /// A picture in the line instead of text: (picture, width, height).
    pub pic: Option<(usize, f32, f32)>,
    /// A web link, for the Markdown and HTML outputs.
    pub link: Option<String>,
}

impl Span {
    pub fn text(text: impl Into<String>, face: Face, size: f32, color: Rgb) -> Self {
        Span { text: text.into(), face, size, color, underline: false, strike: false, highlight: None, rise: 0.0, pic: None, link: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum LineRule {
    /// A multiple of single spacing.
    Auto(f32),
    Exact(f32),
    AtLeast(f32),
}

impl Default for LineRule {
    fn default() -> Self {
        LineRule::Auto(1.0)
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Piece {
    pub span: usize,
    pub text: String,
    pub width: f32,
}

/// One line of a paragraph, ready to draw.
#[derive(Clone, Debug, Default)]
pub(crate) struct Line {
    pub pieces: Vec<Piece>,
    pub width: f32,
    /// The biggest letters on the line.
    pub size: f32,
    /// The tallest picture on the line.
    pub pic: f32,
    /// The line ends its paragraph (or a hard break): it is not stretched when justified.
    pub last: bool,
}

/// Single line spacing for letters of `size`.
pub(crate) const SINGLE: f32 = 1.2;

impl Line {
    pub fn height(&self, rule: LineRule) -> f32 {
        let text = match rule {
            LineRule::Auto(m) => self.size * SINGLE * m,
            LineRule::Exact(p) => return p.max(self.pic.min(p)),
            LineRule::AtLeast(p) => (self.size * SINGLE).max(p),
        };
        text.max(self.pic + self.size * 0.25)
    }
    /// From the top of the line to its baseline.
    pub fn baseline(&self, rule: LineRule) -> f32 {
        let h = self.height(rule);
        let text = self.size * 0.95;
        // Extra room from line spacing goes above the letters, as Word does.
        let extra = match rule {
            LineRule::Auto(_) | LineRule::AtLeast(_) => (h - self.size * SINGLE).max(0.0),
            LineRule::Exact(_) => (h - self.size * SINGLE) * 0.8,
        };
        (text + extra).max(self.pic)
    }
}

const TAB: &str = "    ";

/// Break spans into lines: the first `first` points wide, the rest `width`.
pub(crate) fn wrap(paper: &mut Paper, spans: &[Span], first: f32, width: f32, default_size: f32) -> Vec<Line> {
    let mut lines: Vec<Line> = vec![Line { size: 0.0, ..Default::default() }];
    // The word being gathered: pieces that touch with no space between.
    let mut word: Vec<Piece> = Vec::new();
    let mut gap: Vec<Piece> = Vec::new();

    fn room(lines: &[Line], first: f32, width: f32) -> f32 {
        if lines.len() == 1 { first } else { width }
    }

    fn add_piece(line: &mut Line, p: Piece, spans: &[Span]) {
        let s = &spans[p.span];
        if let Some((_, _, h)) = s.pic {
            line.pic = line.pic.max(h);
        } else {
            line.size = line.size.max(s.size);
        }
        line.width += p.width;
        match line.pieces.last_mut() {
            Some(last) if last.span == p.span && spans[p.span].pic.is_none() => {
                last.text.push_str(&p.text);
                last.width += p.width;
            }
            _ => line.pieces.push(p),
        }
    }

    let flush = |paper: &mut Paper, lines: &mut Vec<Line>, word: &mut Vec<Piece>, gap: &mut Vec<Piece>| {
        if word.is_empty() {
            // Spaces at the end stay where they are, so a run of spaces in the text is kept.
            return;
        }
        let ww: f32 = word.iter().map(|p| p.width).sum();
        let gw: f32 = gap.iter().map(|p| p.width).sum();
        let cur = lines.last().unwrap();
        let max = room(lines, first, width);
        if !cur.pieces.is_empty() && cur.width + gw + ww > max + 0.01 {
            lines.push(Line::default());
            gap.clear();
        } else {
            for g in gap.drain(..) {
                add_piece(lines.last_mut().unwrap(), g, spans);
            }
        }
        let max = room(lines, first, width);
        if ww > max && lines.last().unwrap().pieces.is_empty() {
            // One word longer than the line: cut it where it fits.
            for p in word.drain(..) {
                let s = &spans[p.span];
                if s.pic.is_some() {
                    add_piece(lines.last_mut().unwrap(), p, spans);
                    continue;
                }
                let mut piece = String::new();
                for c in p.text.chars() {
                    piece.push(c);
                    let w = paper.text_width(&piece, s.face, s.size);
                    let max = room(lines, first, width);
                    if lines.last().unwrap().width + w > max && piece.chars().count() > 1 {
                        let last = piece.pop().unwrap();
                        let w = paper.text_width(&piece, s.face, s.size);
                        add_piece(lines.last_mut().unwrap(), Piece { span: p.span, text: std::mem::take(&mut piece), width: w }, spans);
                        lines.push(Line::default());
                        piece.push(last);
                    }
                }
                if !piece.is_empty() {
                    let w = paper.text_width(&piece, s.face, s.size);
                    add_piece(lines.last_mut().unwrap(), Piece { span: p.span, text: piece, width: w }, spans);
                }
            }
        } else {
            for p in word.drain(..) {
                add_piece(lines.last_mut().unwrap(), p, spans);
            }
        }
    };

    for (i, span) in spans.iter().enumerate() {
        if let Some((_, w, _)) = span.pic {
            flush(paper, &mut lines, &mut word, &mut gap);
            word.push(Piece { span: i, text: String::new(), width: w });
            flush(paper, &mut lines, &mut word, &mut gap);
            continue;
        }
        let mut buf = String::new();
        let mut buf_space = false;
        let push_buf = |paper: &mut Paper, buf: &mut String, space: bool, word: &mut Vec<Piece>, gap: &mut Vec<Piece>| {
            if buf.is_empty() {
                return;
            }
            let w = paper.text_width(buf, span.face, span.size);
            let p = Piece { span: i, text: std::mem::take(buf), width: w };
            if space { gap.push(p) } else { word.push(p) }
        };
        for c in span.text.chars() {
            match c {
                '\n' => {
                    push_buf(paper, &mut buf, buf_space, &mut word, &mut gap);
                    flush(paper, &mut lines, &mut word, &mut gap);
                    gap.clear();
                    let line = lines.last_mut().unwrap();
                    line.last = true;
                    if line.size == 0.0 && line.pic == 0.0 {
                        line.size = span.size;
                    }
                    lines.push(Line::default());
                }
                ' ' | '\t' => {
                    if !buf_space {
                        push_buf(paper, &mut buf, false, &mut word, &mut gap);
                        flush(paper, &mut lines, &mut word, &mut gap);
                        buf_space = true;
                    }
                    if c == '\t' { buf.push_str(TAB) } else { buf.push(' ') }
                }
                c if c.is_control() => {}
                c => {
                    if buf_space {
                        push_buf(paper, &mut buf, true, &mut word, &mut gap);
                        buf_space = false;
                    }
                    buf.push(c);
                }
            }
        }
        push_buf(paper, &mut buf, buf_space, &mut word, &mut gap);
    }
    flush(paper, &mut lines, &mut word, &mut gap);
    if let Some(last) = lines.last_mut() {
        last.last = true;
    }
    // A line with nothing on it still has the height of the letters around it.
    let mut fallback = spans.iter().find(|s| s.pic.is_none()).map(|s| s.size).unwrap_or(default_size);
    for line in &mut lines {
        if line.size == 0.0 {
            line.size = if line.pic > 0.0 { 0.0 } else { fallback };
        } else {
            fallback = line.size;
        }
    }
    // Lines that only end with a hard break and an empty line after keep both.
    if lines.len() > 1 && lines.last().map(|l| l.pieces.is_empty()).unwrap_or(false) && spans.last().map(|s| !s.text.ends_with('\n')).unwrap_or(true) {
        lines.pop();
        if let Some(l) = lines.last_mut() {
            l.last = true;
        }
    }
    lines
}

/// Draw one line with its left edge at `x` and its baseline at `baseline`, in a box `avail`
/// points wide.
pub(crate) fn draw_line(paper: &mut Paper, pics: &mut Pictures, spans: &[Span], line: &Line, x: f32, baseline: f32, avail: f32, align: Align) {
    // Spaces at the end of a line take no room.
    let mut pieces: Vec<Piece> = line.pieces.clone();
    let mut width = line.width;
    while let Some(last) = pieces.last_mut() {
        let s = &spans[last.span];
        if s.pic.is_some() {
            break;
        }
        let trimmed = last.text.trim_end_matches(' ').to_string();
        if trimmed.len() == last.text.len() {
            break;
        }
        let new_w = if trimmed.is_empty() { 0.0 } else { paper.text_width(&trimmed, s.face, s.size) };
        width -= last.width - new_w;
        last.width = new_w;
        last.text = trimmed;
        if last.text.is_empty() {
            pieces.pop();
        } else {
            break;
        }
    }
    let spare = (avail - width).max(0.0);
    let mut x = match align {
        Align::Center => x + spare / 2.0,
        Align::Right => x + spare,
        _ => x,
    };
    // Justified lines share the spare room between their spaces.
    let gaps: usize = if align == Align::Justify && !line.last { pieces.iter().map(|p| p.text.matches(' ').count()).sum() } else { 0 };
    let extra = if gaps > 0 && spare < avail * 0.4 { spare / gaps as f32 } else { 0.0 };
    for p in &pieces {
        let s = &spans[p.span];
        if let Some((id, w, h)) = s.pic {
            pics.draw(paper, id, x, baseline - h, w, h);
            x += w;
            continue;
        }
        let y = baseline - s.rise;
        if let Some(bg) = s.highlight {
            paper.rect(x, y - s.size * 0.9, p.width + extra * p.text.matches(' ').count() as f32, s.size * 1.15, bg);
        }
        let start = x;
        if extra > 0.0 && p.text.contains(' ') {
            // Word by word, so each space can grow.
            for (k, part) in p.text.split(' ').enumerate() {
                if k > 0 {
                    x += paper.text_width(" ", s.face, s.size) + extra;
                }
                if !part.is_empty() {
                    x += paper.text(x, y, part, s.face, s.size, s.color);
                }
            }
        } else {
            let w = paper.text(x, y, &p.text, s.face, s.size, s.color);
            x += if w == 0.0 { p.width } else { w };
        }
        if s.underline {
            let uy = y + s.size * 0.12;
            paper.line(start, uy, x, uy, (s.size * 0.06).max(0.4), s.color);
        }
        if s.strike {
            let sy = y - s.size * 0.28;
            paper.line(start, sy, x, sy, (s.size * 0.06).max(0.4), s.color);
        }
    }
}

// ---------- Shapes ----------

const KAPPA: f32 = 0.552_284_8;

pub(crate) fn rect_path(x: f32, y: f32, w: f32, h: f32) -> Vec<Seg> {
    vec![Seg::Move(x, y), Seg::Line(x + w, y), Seg::Line(x + w, y + h), Seg::Line(x, y + h), Seg::Close]
}

pub(crate) fn ellipse_path(x: f32, y: f32, w: f32, h: f32) -> Vec<Seg> {
    let (rx, ry) = (w / 2.0, h / 2.0);
    let (cx, cy) = (x + rx, y + ry);
    let (kx, ky) = (rx * KAPPA, ry * KAPPA);
    vec![
        Seg::Move(cx + rx, cy),
        Seg::Curve(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry),
        Seg::Curve(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy),
        Seg::Curve(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry),
        Seg::Curve(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy),
        Seg::Close,
    ]
}

pub(crate) fn round_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<Seg> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = r * KAPPA;
    vec![
        Seg::Move(x + r, y),
        Seg::Line(x + w - r, y),
        Seg::Curve(x + w - r + k, y, x + w, y + r - k, x + w, y + r),
        Seg::Line(x + w, y + h - r),
        Seg::Curve(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h),
        Seg::Line(x + r, y + h),
        Seg::Curve(x + r - k, y + h, x, y + h - r + k, x, y + h - r),
        Seg::Line(x, y + r),
        Seg::Curve(x, y + r - k, x + r - k, y, x + r, y),
        Seg::Close,
    ]
}

pub(crate) fn polygon(points: &[(f32, f32)]) -> Vec<Seg> {
    let mut out = Vec::with_capacity(points.len() + 1);
    for (i, (x, y)) in points.iter().enumerate() {
        out.push(if i == 0 { Seg::Move(*x, *y) } else { Seg::Line(*x, *y) });
    }
    out.push(Seg::Close);
    out
}

/// How many pages, for the result card.
pub(crate) fn pages_note(n: usize) -> String {
    if n == 1 { "1 page".into() } else { format!("{n} pages") }
}

#[cfg(test)]
pub(crate) mod fixtures {
    //! Office files made by hand for the tests.
    use std::io::Write;
    use std::path::Path;

    /// Write a zip with these parts.
    pub fn zip(path: &Path, parts: &[(&str, &[u8])]) {
        let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        for (name, bytes) in parts {
            w.start_file(*name, o).unwrap();
            w.write_all(bytes).unwrap();
        }
        w.finish().unwrap();
    }

    /// A small PNG of one colour.
    pub fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(img).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    /// The words of a PDF, and how many pages it has, and how many pictures are inside.
    pub fn read_pdf(path: &Path) -> (String, usize, usize) {
        let doc = lopdf::Document::load(path).unwrap();
        let pages: Vec<u32> = doc.get_pages().into_keys().collect();
        let text = doc.extract_text(&pages).unwrap_or_default();
        let pictures = doc.objects.values().filter(|o| matches!(o, lopdf::Object::Stream(s) if s.dict.get(b"Subtype").ok().and_then(|v| v.as_name().ok()) == Some(b"Image".as_slice()))).count();
        (text, pages.len(), pictures)
    }

    /// The size of the first page.
    pub fn page_size(path: &Path) -> (f32, f32) {
        let doc = lopdf::Document::load(path).unwrap();
        let (_, id) = doc.get_pages().into_iter().next().unwrap();
        let page = doc.get_dictionary(id).unwrap();
        let mb = page.get(b"MediaBox").unwrap().as_array().unwrap();
        let num = |o: &lopdf::Object| o.as_float().or_else(|_| o.as_i64().map(|v| v as f32)).unwrap();
        (num(&mb[2]) - num(&mb[0]), num(&mb[3]) - num(&mb[1]))
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::TempDir;
    use super::*;

    #[test]
    fn office_files_are_known_by_what_is_inside() {
        let dir = TempDir::new("office-sniff");
        let p = dir.path("letter.bin");
        fixtures::zip(&p, &[("word/document.xml", b"<w:document/>")]);
        assert_eq!(sniff_office(&p), Some(OfficeKind::Docx));
        assert!(OfficeKind::Docx.built_in() && !OfficeKind::Doc.built_in() && OfficeKind::Ods.built_in());
        fixtures::zip(&p, &[("ppt/presentation.xml", b"<p/>")]);
        assert_eq!(sniff_office(&p), Some(OfficeKind::Pptx));
        fixtures::zip(&p, &[("xl/workbook.xml", b"<w/>")]);
        assert_eq!(sniff_office(&p), Some(OfficeKind::Xlsx));
        fixtures::zip(&p, &[("mimetype", b"application/vnd.oasis.opendocument.text"), ("content.xml", b"<x/>")]);
        assert_eq!(sniff_office(&p), Some(OfficeKind::Odt));
        fixtures::zip(&p, &[("mimetype", b"application/vnd.oasis.opendocument.spreadsheet")]);
        assert_eq!(sniff_office(&p), Some(OfficeKind::Ods));
        fixtures::zip(&p, &[("mimetype", b"application/vnd.oasis.opendocument.presentation")]);
        assert_eq!(sniff_office(&p), Some(OfficeKind::Odp));
        fixtures::zip(&p, &[("hello.txt", b"hi")]);
        assert_eq!(sniff_office(&p), None);
        std::fs::write(&p, b"{\\rtf1\\ansi Hello}").unwrap();
        assert_eq!(sniff_office(&p), Some(OfficeKind::Rtf));
        std::fs::write(&p, b"plain words").unwrap();
        assert_eq!(sniff_office(&p), None);
        // Old binary files, by the streams inside.
        std::fs::write(&p, ole(&["Root Entry", "WordDocument", "1Table"])).unwrap();
        assert_eq!(sniff_office(&p), Some(OfficeKind::Doc));
        std::fs::write(&p, ole(&["Root Entry", "Workbook"])).unwrap();
        assert_eq!(sniff_office(&p), Some(OfficeKind::Xls));
        std::fs::write(&p, ole(&["Root Entry", "Current User", "PowerPoint Document"])).unwrap();
        assert_eq!(sniff_office(&p), Some(OfficeKind::Ppt));
        std::fs::write(&p, ole(&["Root Entry", "EncryptedInfo", "EncryptedPackage"])).unwrap();
        assert_eq!(sniff_office(&p), None);
        assert!(is_locked(&p));
        // A broken compound file falls back to the name.
        let doc = dir.path("old.doc");
        let mut broken = OLE_MAGIC.to_vec();
        broken.extend_from_slice(&[0u8; 100]);
        std::fs::write(&doc, broken).unwrap();
        assert_eq!(sniff_office(&doc), Some(OfficeKind::Doc));
    }

    /// A compound file with one sector of allocation table and the directory after it.
    fn ole(names: &[&str]) -> Vec<u8> {
        let mut out = vec![0u8; 512];
        out[..8].copy_from_slice(&OLE_MAGIC);
        out[0x1A] = 0x3E;
        out[0x1C] = 0xFE;
        out[0x1D] = 0xFF;
        out[0x1E] = 9;
        out[0x20] = 6;
        out[0x2C] = 1;
        out[0x30..0x34].copy_from_slice(&1u32.to_le_bytes());
        for i in 0..109 {
            let v: u32 = if i == 0 { 0 } else { 0xFFFF_FFFF };
            out[0x4C + i * 4..0x50 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        let mut fat = vec![0xFFu8; 512];
        fat[0..4].copy_from_slice(&0xFFFF_FFFDu32.to_le_bytes());
        fat[4..8].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes());
        out.extend_from_slice(&fat);
        let mut dir = vec![0u8; 512];
        for (i, name) in names.iter().take(4).enumerate() {
            let e = &mut dir[i * 128..(i + 1) * 128];
            let units: Vec<u16> = name.encode_utf16().collect();
            for (k, u) in units.iter().enumerate() {
                e[k * 2..k * 2 + 2].copy_from_slice(&u.to_le_bytes());
            }
            let len = (units.len() as u16 + 1) * 2;
            e[0x40..0x42].copy_from_slice(&len.to_le_bytes());
            e[0x42] = if i == 0 { 5 } else { 2 };
        }
        out.extend_from_slice(&dir);
        out
    }

    #[test]
    fn one_way_in_picks_the_converter() {
        let dir = TempDir::new("office-any");
        let p = dir.path("letter.docx");
        super::super::office_docx::tests::make_docx(&p, &super::super::office_docx::tests::para("Hello there"), &[], "");
        let out = super::super::office_docx::tests::ctx_run(|ctx| to_pdf(&p, ctx)).unwrap();
        assert!(fixtures::read_pdf(&out.outputs[0]).0.contains("Hello there"));
        let rtf = dir.path("old.rtf");
        std::fs::write(&rtf, b"{\\rtf1 Hello}").unwrap();
        // Without Office or LibreOffice the message says what to do. With one, the real
        // program is tried in the ignored test of office_exact instead.
        if exact_available_for(OfficeKind::Rtf).is_none() {
            let r = super::super::office_docx::tests::ctx_run(|ctx| to_pdf(&rtf, ctx));
            assert!(matches!(r, Err(super::super::Fail::Msg(m)) if m.contains("Save it as .docx first")));
        }
        assert!(needs_exact_message(OfficeKind::Ppt).contains("old PowerPoint file"));
        let other = dir.path("notes.txt");
        std::fs::write(&other, b"just words").unwrap();
        assert!(super::super::office_docx::tests::ctx_run(|ctx| to_pdf(&other, ctx)).is_err());
    }

    #[test]
    fn xml_is_read_into_a_tree() {
        let xml = "<?xml version=\"1.0\"?><w:document xmlns:w=\"x\"><w:body><w:p><w:r><w:t xml:space=\"preserve\"> Fish &amp; chips &#x263A; </w:t></w:r></w:p><w:p a=\"&lt;b&gt;\"/></w:body></w:document>";
        let root = parse_xml(xml.as_bytes()).unwrap();
        assert_eq!(root.name, "document");
        let body = root.child("body").unwrap();
        assert_eq!(body.children("p").count(), 2);
        assert_eq!(root.find("t").unwrap().text(), " Fish & chips \u{263A} ");
        assert_eq!(body.children("p").nth(1).unwrap().attr("a"), Some("<b>"));
        assert_eq!(resolve("ppt/slides", "../media/image1.png"), "ppt/media/image1.png");
        assert_eq!(resolve("word", "/word/media/a.png"), "word/media/a.png");
    }

    #[test]
    fn lines_wrap_and_keep_their_words() {
        let mut paper = Paper::with_book(300.0, 300.0, super::super::paper::FontBook::builtin("F"));
        let spans = vec![
            Span::text("The quick brown fox ", Face::Regular, 10.0, [0.0; 3]),
            Span::text("jumps", Face::Bold, 10.0, [0.0; 3]),
            Span::text(" over the lazy dog.\nNew line", Face::Regular, 10.0, [0.0; 3]),
        ];
        let lines = wrap(&mut paper, &spans, 80.0, 80.0, 10.0);
        assert!(lines.len() >= 4, "{lines:?}");
        for l in &lines {
            assert!(l.width <= 80.5 + 3.0, "{l:?}");
        }
        let all: String = lines.iter().flat_map(|l| l.pieces.iter().map(|p| p.text.clone())).collect::<Vec<_>>().join("|");
        assert!(all.contains("jumps"), "{all}");
        assert!(lines.last().unwrap().pieces.iter().any(|p| p.text.contains("New")), "{lines:?}");
        // One long word is cut where it fits.
        let long = vec![Span::text("x".repeat(80), Face::Regular, 10.0, [0.0; 3])];
        assert!(wrap(&mut paper, &long, 60.0, 60.0, 10.0).len() > 3);
    }
}
