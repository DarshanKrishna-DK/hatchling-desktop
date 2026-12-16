//! Paper: writing words, lines and pictures onto PDF pages.
//!
//! Used to lay out Markdown, invoices and receipts, and to write on pages that already exist
//! (a watermark, page numbers, a signature).
//!
//! Letters: a font from this computer is put inside the PDF, cut down to the letters that are
//! used, so any reader shows the same thing and signs such as the rupee work. Segoe UI on
//! Windows, Arial on macOS, DejaVu elsewhere. A letter the font does not have is looked for in
//! the system's symbol font. When no font file can be used, the fonts every PDF reader has
//! built in take over (Helvetica and Courier), which only know western letters.
//!
//! There is no shaping here: scripts that join or reorder their letters are not laid out well.

use super::images;
use image::DynamicImage;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use subsetter::GlyphRemapper;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Face {
    Regular,
    Bold,
    Italic,
    Mono,
}

/// Red, green and blue from 0 to 1.
pub type Rgb = [f32; 3];

/// One step of a path for `Paper::path`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    /// Two control points, then the end point.
    Curve(f32, f32, f32, f32, f32, f32),
    Close,
}

pub const BLACK: Rgb = [0.09, 0.09, 0.11];
pub const GREY: Rgb = [0.42, 0.43, 0.47];
pub const PALE: Rgb = [0.93, 0.93, 0.95];

/// "#1A2B3C" as a colour. Anything else gives `None`.
pub fn hex_rgb(hex: &str) -> Option<Rgb> {
    let h = hex.trim().trim_start_matches('#');
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    Some([(n >> 16 & 255) as f32 / 255.0, (n >> 8 & 255) as f32 / 255.0, (n & 255) as f32 / 255.0])
}

// ---------- Fonts ----------

/// A font file from this computer, being cut down to the glyphs that are used.
struct FileFont {
    data: Vec<u8>,
    units: f32,
    ascent: f32,
    descent: f32,
    cap: f32,
    bbox: [f32; 4],
    italic: bool,
    /// Letter to (glyph in the file, advance in font units). `None` when the font lacks it.
    seen: HashMap<char, Option<(u16, f32)>>,
    remap: GlyphRemapper,
    /// Glyph in the PDF to (the letter it stands for, its width in thousandths).
    used: BTreeMap<u16, (char, f32)>,
}

enum Source {
    File(Box<FileFont>),
    Builtin { name: &'static str, widths: Option<&'static [u16; 95]> },
}

struct Font {
    source: Source,
    /// The name pages use for it, such as "HF1".
    name: String,
}

/// Widths of Helvetica and Helvetica Bold for the letters from space to tilde, in thousandths.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500,
    667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556,
    500, 722, 500, 500, 500, 334, 260, 334, 584,
];
const HELVETICA_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667, 611, 778, 722, 278, 556,
    722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611, 611, 611, 389, 556, 333, 611,
    556, 778, 556, 556, 500, 389, 280, 389, 584,
];

/// The byte a built in font uses for a letter (the Windows western set), or a question mark.
fn win_ansi(c: char) -> u8 {
    match c {
        ' '..='~' => c as u8,
        '\u{a0}'..='\u{ff}' => c as u32 as u8,
        '\u{20ac}' => 0x80,
        '\u{2026}' => 0x85,
        '\u{2018}' => 0x91,
        '\u{2019}' => 0x92,
        '\u{201c}' => 0x93,
        '\u{201d}' => 0x94,
        '\u{2022}' => 0x95,
        '\u{2013}' => 0x96,
        '\u{2014}' => 0x97,
        '\u{2122}' => 0x99,
        _ => b'?',
    }
}

fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if cfg!(windows) {
        let root = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        dirs.push(root.join("Fonts"));
    } else if cfg!(target_os = "macos") {
        dirs.push(PathBuf::from("/System/Library/Fonts/Supplemental"));
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
    } else {
        dirs.push(PathBuf::from("/usr/share/fonts/truetype/dejavu"));
        dirs.push(PathBuf::from("/usr/share/fonts/TTF"));
    }
    dirs
}

/// File names to try for a face, the best first.
fn file_names(face: Face) -> &'static [&'static str] {
    match face {
        Face::Regular => &["segoeui.ttf", "arial.ttf", "Arial.ttf", "DejaVuSans.ttf"],
        Face::Bold => &["segoeuib.ttf", "arialbd.ttf", "Arial Bold.ttf", "DejaVuSans-Bold.ttf"],
        Face::Italic => &["segoeuii.ttf", "ariali.ttf", "Arial Italic.ttf", "DejaVuSans-Oblique.ttf"],
        Face::Mono => &["consola.ttf", "cour.ttf", "Courier New.ttf", "DejaVuSansMono.ttf"],
    }
}

/// Fonts to look in for a sign the main font lacks.
const SYMBOL_FILES: &[&str] = &["seguisym.ttf", "seguiemj.ttf", "Apple Symbols.ttf", "DejaVuSans.ttf"];

fn load_file(names: &[&str]) -> Option<FileFont> {
    for dir in font_dirs() {
        for name in names {
            let Ok(data) = std::fs::read(dir.join(name)) else { continue };
            if let Some(font) = parse_font(data) {
                return Some(font);
            }
        }
    }
    None
}

fn parse_font(data: Vec<u8>) -> Option<FileFont> {
    let face = ttf_parser::Face::parse(&data, 0).ok()?;
    // Only TrueType outlines, and only fonts whose maker allows them inside documents.
    if face.tables().glyf.is_none() || !face.is_subsetting_allowed() || face.permissions() == Some(ttf_parser::Permissions::Restricted) {
        return None;
    }
    let units = face.units_per_em() as f32;
    let b = face.global_bounding_box();
    let font = FileFont {
        units,
        ascent: face.ascender() as f32,
        descent: face.descender() as f32,
        cap: face.capital_height().map(|c| c as f32).unwrap_or(units * 0.7),
        bbox: [b.x_min as f32, b.y_min as f32, b.x_max as f32, b.y_max as f32],
        italic: face.is_italic(),
        seen: HashMap::new(),
        remap: GlyphRemapper::new(),
        used: BTreeMap::new(),
        data: Vec::new(),
    };
    Some(FileFont { data, ..font })
}

impl FileFont {
    /// Look up every letter of `s` that has not been seen yet.
    fn learn(&mut self, s: &str) {
        if s.chars().all(|c| self.seen.contains_key(&c)) {
            return;
        }
        let Ok(face) = ttf_parser::Face::parse(&self.data, 0) else { return };
        for c in s.chars() {
            self.seen.entry(c).or_insert_with(|| {
                let gid = face.glyph_index(c)?;
                Some((gid.0, face.glyph_hor_advance(gid).unwrap_or(0) as f32))
            });
        }
    }

    fn has(&mut self, c: char) -> bool {
        if !self.seen.contains_key(&c) {
            self.learn(c.encode_utf8(&mut [0; 4]));
        }
        matches!(self.seen.get(&c), Some(Some(_)))
    }
}

/// One stretch of letters that all come from the same font.
struct Run {
    font: usize,
    /// The string as it goes into the page, with its brackets.
    code: Vec<u8>,
    /// Width in thousandths of the font size.
    width: f32,
}

/// The fonts of one document.
pub struct FontBook {
    fonts: Vec<Font>,
    faces: HashMap<Face, usize>,
    /// Font files to try first for a face, such as the family a document was written in.
    preferred: HashMap<Face, Vec<String>>,
    /// The symbol font, once it has been looked for.
    symbols: Option<Option<usize>>,
    prefix: &'static str,
    files: bool,
}

impl FontBook {
    /// `prefix` starts the names pages use for the fonts; it must not clash with names already
    /// on a page that is being written on.
    pub fn new(prefix: &'static str) -> Self {
        Self { fonts: Vec::new(), faces: HashMap::new(), preferred: HashMap::new(), symbols: None, prefix, files: true }
    }

    /// Try these font files first for `face` (file names such as "calibri.ttf"). Files that are
    /// not on this computer are skipped and the usual fonts take over.
    pub fn prefer(&mut self, face: Face, files: &[&str]) {
        if !self.faces.contains_key(&face) {
            self.preferred.insert(face, files.iter().map(|s| s.to_string()).collect());
        }
    }

    /// Only the fonts built into PDF readers. For computers with no usable font file, and tests.
    pub fn builtin(prefix: &'static str) -> Self {
        Self { files: false, ..Self::new(prefix) }
    }

    fn add(&mut self, source: Source) -> usize {
        let name = format!("{}{}", self.prefix, self.fonts.len() + 1);
        self.fonts.push(Font { source, name });
        self.fonts.len() - 1
    }

    fn face(&mut self, face: Face) -> usize {
        if let Some(i) = self.faces.get(&face) {
            return *i;
        }
        let preferred = self.preferred.get(&face).map(|names| names.iter().map(String::as_str).collect::<Vec<_>>()).unwrap_or_default();
        let from_file = if !self.files {
            None
        } else {
            (!preferred.is_empty()).then(|| load_file(&preferred)).flatten().or_else(|| load_file(file_names(face)))
        };
        let source = match from_file {
            Some(f) => Source::File(Box::new(f)),
            None => match face {
                Face::Regular => Source::Builtin { name: "Helvetica", widths: Some(&HELVETICA) },
                Face::Bold => Source::Builtin { name: "Helvetica-Bold", widths: Some(&HELVETICA_BOLD) },
                Face::Italic => Source::Builtin { name: "Helvetica-Oblique", widths: Some(&HELVETICA) },
                Face::Mono => Source::Builtin { name: "Courier", widths: None },
            },
        };
        let i = self.add(source);
        self.faces.insert(face, i);
        i
    }

    fn symbol_font(&mut self) -> Option<usize> {
        if let Some(known) = self.symbols {
            return known;
        }
        let found = if self.files { load_file(SYMBOL_FILES) } else { None };
        let i = found.map(|f| self.add(Source::File(Box::new(f))));
        self.symbols = Some(i);
        i
    }

    /// Split `s` into runs, each from one font, ready for a page.
    fn runs(&mut self, s: &str, face: Face) -> Vec<Run> {
        let main = self.face(face);
        if let Source::File(f) = &mut self.fonts[main].source {
            f.learn(s);
        }
        let mut out: Vec<Run> = Vec::new();
        for c in s.chars().filter(|c| !c.is_control()) {
            // Which font shows this letter?
            let mut font = main;
            let missing = match &mut self.fonts[main].source {
                Source::File(f) => !f.has(c),
                Source::Builtin { .. } => false,
            };
            if missing {
                if let Some(sym) = self.symbol_font() {
                    if let Source::File(sf) = &mut self.fonts[sym].source {
                        if sf.has(c) {
                            font = sym;
                        }
                    }
                }
            }
            if out.last().map(|r| r.font != font).unwrap_or(true) {
                out.push(Run { font, code: Vec::new(), width: 0.0 });
            }
            let run = out.last_mut().unwrap();
            match &mut self.fonts[font].source {
                Source::File(f) => {
                    // A letter no font has is drawn as the font's "missing" box (glyph 0).
                    let (gid, advance) = f.seen.get(&c).copied().flatten().unwrap_or((0, f.units * 0.5));
                    let new = f.remap.remap(gid);
                    let width = advance * 1000.0 / f.units;
                    f.used.entry(new).or_insert((c, width));
                    run.code.extend_from_slice(format!("{new:04X}").as_bytes());
                    run.width += width;
                }
                Source::Builtin { widths, .. } => {
                    let b = win_ansi(c);
                    if matches!(b, b'(' | b')' | b'\\') {
                        run.code.push(b'\\');
                    }
                    run.code.push(b);
                    run.width += match widths {
                        None => 600.0,
                        Some(w) if (32..127).contains(&b) => w[b as usize - 32] as f32,
                        Some(_) => 556.0,
                    };
                }
            }
        }
        for run in &mut out {
            let (open, close) = if matches!(self.fonts[run.font].source, Source::File(_)) { (b'<', b'>') } else { (b'(', b')') };
            run.code.insert(0, open);
            run.code.push(close);
        }
        out
    }

    /// How wide `s` is at `size`, in points.
    pub fn width(&mut self, s: &str, face: Face, size: f32) -> f32 {
        self.runs(s, face).iter().map(|r| r.width).sum::<f32>() * size / 1000.0
    }

    /// The page operators that show `s` at the current text position, and how wide it is.
    pub fn show(&mut self, s: &str, face: Face, size: f32) -> (Vec<u8>, f32) {
        let mut ops = Vec::new();
        let mut width = 0.0;
        for run in self.runs(s, face) {
            ops.extend_from_slice(format!("/{} {size:.2} Tf ", self.fonts[run.font].name).as_bytes());
            ops.extend_from_slice(&run.code);
            ops.extend_from_slice(b" Tj ");
            width += run.width;
        }
        (ops, width * size / 1000.0)
    }

    /// Write the fonts into `doc`. Returns the name and object of each, for the pages' resources.
    pub fn embed(self, doc: &mut Document) -> Vec<(String, ObjectId)> {
        let mut out = Vec::new();
        for (n, font) in self.fonts.into_iter().enumerate() {
            let id = match font.source {
                Source::Builtin { name, .. } => doc.add_object(dictionary! {
                    "Type" => "Font", "Subtype" => "Type1", "BaseFont" => name, "Encoding" => "WinAnsiEncoding",
                }),
                Source::File(f) => {
                    if f.used.is_empty() {
                        continue;
                    }
                    embed_file_font(doc, *f, n)
                }
            };
            out.push((font.name, id));
        }
        out
    }
}

fn embed_file_font(doc: &mut Document, f: FileFont, n: usize) -> ObjectId {
    // Six letters and a plus sign in front of the name mark a font that is only partly there.
    let tag: String = (0..6).map(|i| (b'A' + ((n * 7 + i * 3 + f.used.len()) % 26) as u8) as char).collect();
    let base = format!("{tag}+Hatchling{}", n + 1);
    let k = 1000.0 / f.units;

    // The file cut down to the glyphs used. If that fails the whole file goes in, with a
    // table that leads from our numbers to the file's.
    let (file, map): (Vec<u8>, Object) = match subsetter::subset(&f.data, 0, &f.remap) {
        Ok(small) => (small, "Identity".into()),
        Err(_) => {
            let table: Vec<u8> = f.remap.remapped_gids().flat_map(|old| old.to_be_bytes()).collect();
            let mut s = Stream::new(dictionary! {}, table);
            let _ = s.compress();
            (f.data.clone(), Object::Reference(doc.add_object(s)))
        }
    };
    let mut file_stream = Stream::new(dictionary! { "Length1" => file.len() as i64 }, file);
    let _ = file_stream.compress();
    let file_id = doc.add_object(file_stream);

    let descriptor = doc.add_object(dictionary! {
        "Type" => "FontDescriptor",
        "FontName" => Object::Name(base.clone().into_bytes()),
        "Flags" => 4,
        "FontBBox" => f.bbox.iter().map(|v| Object::Real((v * k) as f64)).collect::<Vec<_>>(),
        "ItalicAngle" => if f.italic { -12 } else { 0 },
        "Ascent" => Object::Real((f.ascent * k) as f64),
        "Descent" => Object::Real((f.descent * k) as f64),
        "CapHeight" => Object::Real((f.cap * k) as f64),
        "StemV" => 80,
        "FontFile2" => file_id,
    });

    let widths: Vec<Object> = f.used.iter().flat_map(|(gid, (_, w))| [Object::Integer(*gid as i64), Object::Array(vec![Object::Real(*w as f64)])]).collect();
    let cid = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "CIDFontType2",
        "BaseFont" => Object::Name(base.clone().into_bytes()),
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::string_literal("Adobe"),
            "Ordering" => Object::string_literal("Identity"),
            "Supplement" => 0,
        },
        "FontDescriptor" => descriptor,
        "DW" => 1000,
        "W" => widths,
        "CIDToGIDMap" => map,
    });

    // So that text can be copied and searched: which letter each glyph stands for.
    let mut cmap = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let pairs: Vec<(&u16, &(char, f32))> = f.used.iter().collect();
    for chunk in pairs.chunks(100) {
        cmap.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (gid, (c, _)) in chunk {
            let mut units = [0u16; 2];
            let hex: String = c.encode_utf16(&mut units).iter().map(|u| format!("{u:04X}")).collect();
            cmap.push_str(&format!("<{gid:04X}> <{hex}>\n"));
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    let mut cmap_stream = Stream::new(dictionary! {}, cmap.into_bytes());
    let _ = cmap_stream.compress();
    let to_unicode = doc.add_object(cmap_stream);

    doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type0",
        "BaseFont" => Object::Name(base.into_bytes()),
        "Encoding" => "Identity-H",
        "DescendantFonts" => vec![Object::Reference(cid)],
        "ToUnicode" => to_unicode,
    })
}

// ---------- Pictures ----------

/// Put a picture into `doc`. See-through parts stay see-through. Photos are stored as JPEG.
pub fn image_object(doc: &mut Document, img: &DynamicImage) -> ObjectId {
    let (w, h) = (img.width(), img.height());
    let has_alpha = match img {
        DynamicImage::ImageRgba8(p) => p.pixels().any(|p| p.0[3] != 255),
        DynamicImage::ImageLumaA8(p) => p.pixels().any(|p| p.0[1] != 255),
        _ => false,
    };
    let base = |color: &'static str| {
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => w as i64, "Height" => h as i64,
            "ColorSpace" => color, "BitsPerComponent" => 8,
        }
    };
    if has_alpha {
        let rgba = img.to_rgba8();
        let rgb: Vec<u8> = rgba.pixels().flat_map(|p| [p.0[0], p.0[1], p.0[2]]).collect();
        let alpha: Vec<u8> = rgba.pixels().map(|p| p.0[3]).collect();
        let mut mask = Stream::new(base("DeviceGray"), alpha);
        let _ = mask.compress();
        let mask_id = doc.add_object(mask);
        let mut dict = base("DeviceRGB");
        dict.set("SMask", mask_id);
        let mut stream = Stream::new(dict, rgb);
        let _ = stream.compress();
        return doc.add_object(stream);
    }
    let gray = matches!(img, DynamicImage::ImageLuma8(_) | DynamicImage::ImageLumaA8(_));
    let color = if gray { "DeviceGray" } else { "DeviceRGB" };
    if w as u64 * h as u64 > 200 * 200 {
        if let Ok(jpeg) = images::encode_jpeg(img, 88) {
            let mut dict = base(color);
            dict.set("Filter", "DCTDecode");
            return doc.add_object(Stream::new(dict, jpeg).with_compression(false));
        }
    }
    let (raw, _) = images::flat_pixels(img);
    let mut stream = Stream::new(base(color), raw);
    let _ = stream.compress();
    doc.add_object(stream)
}

// ---------- Pages ----------

/// A new PDF being written, page by page. Distances are in points (72 to the inch) and are
/// measured from the top left corner of the page.
pub struct Paper {
    doc: Document,
    pages_id: ObjectId,
    resources_id: ObjectId,
    kids: Vec<ObjectId>,
    pub width: f32,
    pub height: f32,
    ops: Vec<u8>,
    open: bool,
    book: FontBook,
    images: Vec<ObjectId>,
}

impl Paper {
    pub fn new(width: f32, height: f32) -> Self {
        Self::with_book(width, height, FontBook::new("F"))
    }

    pub fn with_book(width: f32, height: f32, book: FontBook) -> Self {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let resources_id = doc.new_object_id();
        Self { doc, pages_id, resources_id, kids: Vec::new(), width, height, ops: Vec::new(), open: false, book, images: Vec::new() }
    }

    /// A4, upright.
    pub fn a4() -> Self {
        Self::new(595.28, 841.89)
    }

    fn close_page(&mut self) {
        if !self.open {
            return;
        }
        let mut content = Stream::new(dictionary! {}, std::mem::take(&mut self.ops));
        let _ = content.compress();
        let content_id = self.doc.add_object(content);
        let page = self.doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => self.pages_id,
            "MediaBox" => vec![0.into(), 0.into(), Object::Real(self.width as f64), Object::Real(self.height as f64)],
            "Contents" => content_id,
            "Resources" => self.resources_id,
        });
        self.kids.push(page);
        self.open = false;
    }

    /// Start a new page.
    pub fn page(&mut self) {
        self.close_page();
        self.open = true;
    }

    /// Pages so far, counting the one being written.
    pub fn pages(&self) -> usize {
        self.kids.len() + self.open as usize
    }

    fn op(&mut self, s: &str) {
        if !self.open {
            self.page();
        }
        self.ops.extend_from_slice(s.as_bytes());
        self.ops.push(b'\n');
    }

    pub fn text_width(&mut self, s: &str, face: Face, size: f32) -> f32 {
        self.book.width(s, face, size)
    }

    /// Write `s` with its left end at `x` and its baseline at `y`. Returns its width.
    pub fn text(&mut self, x: f32, y: f32, s: &str, face: Face, size: f32, color: Rgb) -> f32 {
        let (show, width) = self.book.show(s, face, size);
        if show.is_empty() {
            return 0.0;
        }
        self.op(&format!("BT {:.3} {:.3} {:.3} rg {:.2} {:.2} Td", color[0], color[1], color[2], x, self.height - y));
        self.ops.extend_from_slice(&show);
        self.op("ET");
        width
    }

    /// Write `s` so that it ends at `right`.
    pub fn text_right(&mut self, right: f32, y: f32, s: &str, face: Face, size: f32, color: Rgb) -> f32 {
        let w = self.text_width(s, face, size);
        self.text(right - w, y, s, face, size, color)
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgb) {
        self.op(&format!("{:.3} {:.3} {:.3} rg {:.2} {:.2} {:.2} {:.2} re f", color[0], color[1], color[2], x, self.height - y - h, w, h));
    }

    /// A filled box with round corners.
    pub fn round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Rgb) {
        let r = radius.min(w / 2.0).min(h / 2.0).max(0.0);
        let k = r * 0.5523;
        let (l, t, rt, b) = (x, self.height - y, x + w, self.height - y - h);
        self.op(&format!(
            "{:.3} {:.3} {:.3} rg {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} l {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} l {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} l {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c f",
            color[0],
            color[1],
            color[2],
            l + r,
            t,
            rt - r,
            t,
            rt - r + k,
            t,
            rt,
            t - r + k,
            rt,
            t - r,
            rt,
            b + r,
            rt,
            b + r - k,
            rt - r + k,
            b,
            rt - r,
            b,
            l + r,
            b,
            l + r - k,
            b,
            l,
            b + r - k,
            l,
            b + r,
            l,
            t - r,
            l,
            t - r + k,
            l + r - k,
            t,
            l + r,
            t
        ));
    }

    pub fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, color: Rgb) {
        self.op(&format!("{:.3} {:.3} {:.3} RG {:.2} w {:.2} {:.2} m {:.2} {:.2} l S", color[0], color[1], color[2], width, x1, self.height - y1, x2, self.height - y2));
    }

    /// Draw a picture in the box given, stretched to fill it.
    pub fn image(&mut self, img: &DynamicImage, x: f32, y: f32, w: f32, h: f32) {
        let handle = self.add_image(img);
        self.draw_image(handle, x, y, w, h);
    }

    /// Put a picture into the document once, to be drawn any number of times with `draw_image`.
    pub fn add_image(&mut self, img: &DynamicImage) -> usize {
        let id = image_object(&mut self.doc, img);
        self.images.push(id);
        self.images.len()
    }

    /// Draw a picture added with `add_image` in the box given, stretched to fill it.
    pub fn draw_image(&mut self, handle: usize, x: f32, y: f32, w: f32, h: f32) {
        self.op(&format!("q {:.2} 0 0 {:.2} {:.2} {:.2} cm /Im{handle} Do Q", w, h, x, self.height - y - h));
    }

    /// A shape made of lines and curves, filled, outlined or both. Points are measured from the
    /// top left corner like everything else here.
    pub fn path(&mut self, segs: &[Seg], fill: Option<Rgb>, stroke: Option<(Rgb, f32)>) {
        if segs.is_empty() || (fill.is_none() && stroke.is_none()) {
            return;
        }
        let h = self.height;
        let mut s = String::new();
        if let Some(c) = fill {
            s.push_str(&format!("{:.3} {:.3} {:.3} rg ", c[0], c[1], c[2]));
        }
        if let Some((c, w)) = stroke {
            s.push_str(&format!("{:.3} {:.3} {:.3} RG {:.2} w ", c[0], c[1], c[2], w.max(0.1)));
        }
        for seg in segs {
            match *seg {
                Seg::Move(x, y) => s.push_str(&format!("{:.2} {:.2} m ", x, h - y)),
                Seg::Line(x, y) => s.push_str(&format!("{:.2} {:.2} l ", x, h - y)),
                Seg::Curve(x1, y1, x2, y2, x, y) => s.push_str(&format!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ", x1, h - y1, x2, h - y2, x, h - y)),
                Seg::Close => s.push_str("h "),
            }
        }
        s.push_str(match (fill.is_some(), stroke.is_some()) {
            (true, true) => "B",
            (true, false) => "f",
            _ => "S",
        });
        self.op(&s);
    }

    /// Start a new page of another size. The pages after it keep that size.
    pub fn page_sized(&mut self, width: f32, height: f32) {
        self.close_page();
        self.width = width;
        self.height = height;
        self.open = true;
    }

    /// Close the last page and hand over the finished document.
    pub fn finish(mut self) -> Document {
        if self.kids.is_empty() && !self.open {
            self.page();
        }
        self.close_page();
        let mut fonts = Dictionary::new();
        for (name, id) in self.book.embed(&mut self.doc) {
            fonts.set(name, id);
        }
        let mut xobjects = Dictionary::new();
        for (i, id) in self.images.iter().enumerate() {
            xobjects.set(format!("Im{}", i + 1), *id);
        }
        self.doc.objects.insert(self.resources_id, Object::Dictionary(dictionary! { "Font" => fonts, "XObject" => xobjects }));
        self.doc.objects.insert(
            self.pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => self.kids.iter().map(|id| Object::Reference(*id)).collect::<Vec<_>>(),
                "Count" => self.kids.len() as i64,
            }),
        );
        let catalog = self.doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => self.pages_id });
        self.doc.trailer.set("Root", catalog);
        self.doc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(doc: &mut Document) -> String {
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let back = Document::load_mem(&bytes).unwrap();
        let pages: Vec<u32> = back.get_pages().into_keys().collect();
        back.extract_text(&pages).unwrap()
    }

    #[test]
    fn colours_from_hex() {
        assert_eq!(hex_rgb("#ff0000"), Some([1.0, 0.0, 0.0]));
        assert_eq!(hex_rgb("00FF00"), Some([0.0, 1.0, 0.0]));
        assert_eq!(hex_rgb("#12"), None);
        assert_eq!(hex_rgb("#zzzzzz"), None);
    }

    #[test]
    fn built_in_fonts_measure() {
        let mut book = FontBook::builtin("F");
        // "Hello" in Helvetica: 722 + 556 + 222 + 222 + 556 thousandths.
        assert!((book.width("Hello", Face::Regular, 10.0) - 22.78).abs() < 0.01);
        assert!((book.width("abc", Face::Mono, 10.0) - 18.0).abs() < 0.01);
        assert!(book.width("Hello", Face::Bold, 10.0) > book.width("Hello", Face::Regular, 10.0));
    }

    #[test]
    fn a_page_of_built_in_text_reads_back() {
        let mut paper = Paper::with_book(300.0, 200.0, FontBook::builtin("F"));
        paper.text(20.0, 40.0, "Total (due): 42", Face::Regular, 12.0, BLACK);
        paper.rect(20.0, 60.0, 100.0, 10.0, PALE);
        paper.line(20.0, 80.0, 120.0, 80.0, 1.0, GREY);
        paper.round_rect(20.0, 90.0, 60.0, 20.0, 6.0, PALE);
        paper.page();
        paper.text_right(280.0, 40.0, "Page two", Face::Bold, 12.0, GREY);
        assert_eq!(paper.pages(), 2);
        let mut doc = paper.finish();
        assert_eq!(doc.get_pages().len(), 2);
        let text = text_of(&mut doc);
        assert!(text.contains("Total (due): 42"), "{text}");
        assert!(text.contains("Page two"));
    }

    #[test]
    fn a_font_from_this_computer_goes_inside_cut_down() {
        let mut book = FontBook::new("F");
        let w = book.width("Total ₹ 1,200", Face::Regular, 12.0);
        if !matches!(book.fonts[0].source, Source::File(_)) {
            // No usable font file here: the built in fonts are tested above.
            return;
        }
        assert!(w > 40.0 && w < 120.0, "{w}");
        let mut paper = Paper::with_book(400.0, 200.0, book);
        paper.text(20.0, 40.0, "Total ₹ 1,200", Face::Regular, 12.0, BLACK);
        paper.text(20.0, 70.0, "Bold and done ✓", Face::Bold, 12.0, BLACK);
        paper.text(20.0, 100.0, "let x = 1;", Face::Mono, 10.0, GREY);
        let mut doc = paper.finish();
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        // Only the letters used are inside: a few thousand bytes, not the whole font.
        assert!(bytes.len() < 80_000, "{} bytes", bytes.len());
        let text = text_of(&mut doc);
        assert!(text.contains("Total ₹ 1,200"), "{text}");
        assert!(text.contains("let x = 1;"));
        assert!(text.contains("Bold and done"));
    }

    #[test]
    fn pictures_keep_their_see_through_parts() {
        let mut doc = Document::with_version("1.5");
        let mut img = image::RgbaImage::from_pixel(8, 8, image::Rgba([10, 200, 30, 255]));
        img.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
        let id = image_object(&mut doc, &DynamicImage::ImageRgba8(img));
        let stream = doc.get_object(id).unwrap().as_stream().unwrap();
        let mask = stream.dict.get(b"SMask").unwrap().as_reference().unwrap();
        let mask = doc.get_object(mask).unwrap().as_stream().unwrap().decompressed_content().unwrap();
        assert_eq!(mask.len(), 64);
        assert_eq!((mask[0], mask[1]), (0, 255));
        // A photo is stored as JPEG.
        let photo = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(300, 300, image::Rgb([90, 90, 200])));
        let id = image_object(&mut doc, &photo);
        assert_eq!(doc.get_object(id).unwrap().as_stream().unwrap().dict.get(b"Filter").unwrap().as_name().unwrap(), b"DCTDecode");
    }
}
