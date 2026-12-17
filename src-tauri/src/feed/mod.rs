//! Feed me: drag files onto the mascot and it does a chore with them, on this computer.
//!
//! This module is the engine. It knows nothing about windows or the mascot:
//!
//! - `inspect` looks at what was fed (by content, not by file name) and offers actions.
//! - `run` does one action. Every action is a plain function from inputs and options to
//!   outputs, reports progress through `Ctx` and stops early when the job is cancelled.
//! - `jobs` runs actions on a small pool of low priority worker threads.
//!
//! Rules every action follows: inputs are never changed or deleted, outputs get a new name
//! next to the input (or in the folder chosen in settings) and never overwrite anything, and
//! nothing leaves the computer.

pub mod archive;
pub mod bench;
pub mod data;
pub mod docs;
pub mod folder;
pub mod hash;
pub mod images;
pub mod info;
pub mod jobs;
pub mod make;
pub mod markdown;
pub mod media;
pub mod meta;
pub mod naming;
pub mod native;
pub mod office;
pub mod office_docx;
pub mod office_exact;
pub mod office_pptx;
pub mod office_xlsx;
pub mod paper;
pub mod pdf;
pub mod pdf_more;
pub mod pictures;
pub mod sniff;
pub mod tables;
pub mod wic;
pub mod oggsound;
#[cfg(test)]
mod formats_check;

use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Heavy actions refuse single files above this size.
pub const MAX_HEAVY_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Pdf,
    Image,
    Zip,
    Folder,
    Video,
    Audio,
    /// A drawing made of shapes (SVG).
    Svg,
    /// A table as text (CSV or TSV).
    Csv,
    Json,
    Markdown,
    Text,
    /// A Word, OpenDocument text or RTF file.
    Word,
    /// A PowerPoint or OpenDocument presentation.
    Slides,
    /// An Excel or OpenDocument spreadsheet.
    Sheet,
    /// A web page.
    Html,
    Yaml,
    Xml,
    /// A 7z, TAR, TAR.GZ or GZ file (ZIP is `Zip`).
    Archive,
    Other,
}

/// One thing that was fed.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub path: String,
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// A PDF that needs a password before anything can be done with it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// What office file it is, for Word, slides and spreadsheets.
    #[serde(skip)]
    pub office: Option<office::OfficeKind>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Choice {
    pub value: &'static str,
    pub label: &'static str,
}

/// One quick question an action asks, answered inline in the ring.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum OptSpec {
    /// Pick one. `list` shows the choices as a short list instead of round pills (for long names).
    Choice { id: &'static str, label: &'static str, choices: Vec<Choice>, default: &'static str, list: bool },
    /// Type a short answer. `secret` hides what is typed (passwords); `optional` allows an empty answer.
    Text { id: &'static str, label: &'static str, placeholder: &'static str, hint: &'static str, secret: bool, optional: bool },
}

#[derive(Debug, Clone, Serialize)]
pub struct Action {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub icon: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<OptSpec>,
    pub primary: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Inspection {
    pub items: Vec<Item>,
    pub actions: Vec<Action>,
    /// A short line for the mascot to say, such as "3 PDFs" or "holiday.jpg".
    pub summary: String,
}

/// Why an action stopped. The message is shown to the user as it is.
#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    Cancelled,
    Msg(String),
}

pub type Res<T> = Result<T, Fail>;

pub fn fail<T>(message: impl Into<String>) -> Res<T> {
    Err(Fail::Msg(message.into()))
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        use std::io::ErrorKind::*;
        Fail::Msg(
            match e.kind() {
                NotFound => "I cannot find that file any more.",
                PermissionDenied => "I am not allowed to read or save there.",
                StorageFull => "The disk is full.",
                _ => "Something went wrong while reading or saving.",
            }
            .into(),
        )
    }
}

/// One line of a report card (What takes space, Find duplicates).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub label: String,
    pub detail: String,
    /// Shown in the file manager when the row is clicked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// 0 to 1, drawn as a bar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fraction: Option<f32>,
    /// A colour to show beside the row, such as "#1A2B3C".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Text that a click on the row puts on the clipboard.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy: Option<String>,
}

impl Row {
    pub fn new(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Row { label: label.into(), detail: detail.into(), path: None, fraction: None, color: None, copy: None }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Report {
    pub title: String,
    pub rows: Vec<Row>,
    pub footer: String,
}

/// What an action made.
#[derive(Debug, Default)]
pub struct Outcome {
    /// Files or folders written. Empty for answers that are text or a report.
    pub outputs: Vec<PathBuf>,
    /// Total size of the inputs and of the outputs, when the point was to save space.
    pub saved: Option<(u64, u64)>,
    /// A short line for the result card, such as "12 pages".
    pub note: Option<String>,
    /// Text put on the clipboard (Copy text, Checksum, Copy path).
    pub text: Option<String>,
    /// Keep `text` off the clipboard until the user asks for it on the card.
    pub quiet: bool,
    pub report: Option<Report>,
}

/// What an action gets besides its inputs and options.
pub struct Ctx<'a> {
    pub cancel: &'a AtomicBool,
    pub progress: &'a (dyn Fn(f32, &str) + Sync),
    /// Where outputs go. `None` means next to each input.
    pub out_dir: Option<&'a Path>,
}

impl Ctx<'_> {
    /// Report progress (0 to 1). Fails when the job was cancelled, so actions stop soon.
    pub fn tick(&self, fraction: f32, note: &str) -> Res<()> {
        self.check()?;
        (self.progress)(fraction.clamp(0.0, 1.0), note);
        Ok(())
    }
    pub fn check(&self) -> Res<()> {
        if self.cancel.load(Ordering::Relaxed) { Err(Fail::Cancelled) } else { Ok(()) }
    }
    /// The folder an output for `input` goes to.
    pub fn dir_for(&self, input: &Path) -> PathBuf {
        match self.out_dir {
            Some(d) => d.to_path_buf(),
            None => input.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(".")),
        }
    }
}

pub fn opt<'a>(options: &'a Value, key: &str, default: &'a str) -> &'a str {
    options.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).unwrap_or(default)
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if v >= 100.0 { format!("{v:.0} {}", UNITS[i]) } else { format!("{v:.1} {}", UNITS[i]) }
}

pub fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

// ---------- Inspect ----------

/// Only this many items get the slower look (page count, picture size).
const DETAIL_LIMIT: usize = 40;

/// Look at what was fed and say what can be done with it. Fast: reads headers only.
pub fn inspect(paths: &[PathBuf]) -> Inspection {
    let mut items = Vec::with_capacity(paths.len());
    for (i, path) in paths.iter().enumerate() {
        let Ok(md) = std::fs::metadata(path) else { continue };
        let (kind, office) = if md.is_dir() { (Kind::Folder, None) } else { sniff::kind_and_office(path) };
        let mut item = Item {
            path: path.display().to_string(),
            name: file_name(path),
            kind,
            size: if md.is_dir() { 0 } else { md.len() },
            pages: None,
            width: None,
            height: None,
            locked: false,
            office,
        };
        if i < DETAIL_LIMIT {
            match kind {
                Kind::Pdf => {
                    item.locked = pdf_more::needs_password(path);
                    item.pages = if item.locked { None } else { pdf::page_count(path) };
                }
                Kind::Image => {
                    if let Some((w, h)) = images::dimensions(path) {
                        item.width = Some(w);
                        item.height = Some(h);
                    }
                }
                _ => {}
            }
        }
        items.push(item);
    }
    let actions = actions_for(&items);
    let summary = summary_of(&items);
    Inspection { items, actions, summary }
}

fn summary_of(items: &[Item]) -> String {
    match items {
        [] => "Nothing I can open".into(),
        [one] => one.name.clone(),
        many => {
            let all = |k: Kind| many.iter().all(|i| i.kind == k);
            if all(Kind::Pdf) {
                plural(many.len(), "PDF", "PDFs")
            } else if all(Kind::Image) {
                plural(many.len(), "picture", "pictures")
            } else if all(Kind::Folder) {
                plural(many.len(), "folder", "folders")
            } else {
                plural(many.len(), "thing", "things")
            }
        }
    }
}

fn choice(id: &'static str, label: &'static str, default: &'static str, choices: &[(&'static str, &'static str)]) -> OptSpec {
    OptSpec::Choice { id, label, default, choices: choices.iter().map(|(value, label)| Choice { value, label }).collect(), list: false }
}

/// A choice with many or long names, shown as a list.
fn list(id: &'static str, label: &'static str, default: &'static str, choices: &[(&'static str, &'static str)]) -> OptSpec {
    OptSpec::Choice { id, label, default, choices: choices.iter().map(|(value, label)| Choice { value, label }).collect(), list: true }
}

fn text(id: &'static str, label: &'static str, placeholder: &'static str, hint: &'static str) -> OptSpec {
    OptSpec::Text { id, label, placeholder, hint, secret: false, optional: false }
}

fn secret(id: &'static str, label: &'static str, hint: &'static str) -> OptSpec {
    OptSpec::Text { id, label, placeholder: "Password", hint, secret: true, optional: false }
}

fn level() -> OptSpec {
    choice("level", "How small", "balanced", &[("light", "Light"), ("balanced", "Balanced"), ("small", "Smallest")])
}

fn action(id: &'static str, label: &'static str, hint: &'static str, icon: &'static str, options: Vec<OptSpec>) -> Action {
    Action { id, label, hint, icon, options, primary: false }
}

/// The actions for what was fed, the best one first. The window shows the first seven and
/// keeps the rest behind More.
pub fn actions_for(items: &[Item]) -> Vec<Action> {
    if items.is_empty() {
        return Vec::new();
    }
    let n = items.len();
    let one = n == 1;
    let all = |k: Kind| items.iter().all(|i| i.kind == k);
    let mut out: Vec<Action> = Vec::new();

    if all(Kind::Pdf) && n >= 2 {
        let order = choice("order", "Order", "name", &[("name", "By name"), ("fed", "As dropped")]);
        out.push(action("pdf.merge", "Merge", "Join them into one PDF", "merge", vec![order.clone()]));
        out.push(action("pdf.merge_shrink", "Merge small", "Join them and make the result smaller", "shrink", vec![order, level()]));
    } else if all(Kind::Pdf) && items[0].locked {
        out.push(action("pdf.unlock", "Unlock", "Save a copy that opens without the password", "unlock", vec![secret("password", "Password", "The password that opens this PDF")]));
    } else if all(Kind::Pdf) {
        let many_pages = items[0].pages.map(|p| p > 1).unwrap_or(true);
        out.push(action("pdf.shrink", "Shrink", "Make the PDF smaller", "shrink", vec![level()]));
        if many_pages {
            out.push(action("pdf.split", "Split", "One PDF for each page", "split", vec![]));
            out.push(action("pdf.pick", "Pick pages", "Keep only the pages you name", "pages", vec![text("pages", "Pages", "1-3, 7", "Such as 1-3, 7")]));
        }
        if native::can_render_pdf() {
            out.push(action("wb.sign", "Sign", "Put your signature on a page", "sign", vec![]));
        }
        out.push(action(
            "pdf.rotate",
            "Rotate",
            "Turn every page",
            "rotate",
            vec![choice("turn", "Turn", "90", &[("90", "Right"), ("270", "Left"), ("180", "Upside down")])],
        ));
        if native::can_render_pdf() {
            out.push(action(
                "pdf.images",
                "To pictures",
                "One picture for each page",
                "images",
                vec![choice("format", "Format", "png", &[("png", "PNG"), ("jpg", "JPG")])],
            ));
        }
        out.push(action("pdf.text", "Copy text", "Put the words on the clipboard", "text", vec![]));
        out.push(action(
            "pdf.protect",
            "Protect",
            "Lock it with a password",
            "lock",
            vec![secret("password", "New password", "Anyone who opens the copy needs this")],
        ));
        out.push(action("pdf.watermark", "Watermark", "Write a word across every page", "watermark", vec![text("text", "Words", "Draft", "Such as Draft or your name")]));
        out.push(action(
            "pdf.numbers",
            "Page numbers",
            "Number every page",
            "numbers",
            vec![choice("where", "Where", "bottom", &[("bottom", "Bottom"), ("corner", "Bottom right"), ("top", "Top right")])],
        ));
        if many_pages {
            out.push(action("pdf.delete", "Delete pages", "Take out the pages you name", "delete", vec![text("pages", "Pages to delete", "2, 5-6", "Such as 2, 5-6")]));
        }
    } else if all(Kind::Image) {
        out.push(action("img.shrink", "Shrink", "Make the file smaller", "shrink", vec![level()]));
        let mut formats = vec![("png", "PNG"), ("jpg", "JPG"), ("webp", "WebP")];
        if pictures::can_avif() {
            formats.push(("avif", "AVIF"));
        }
        formats.extend([("gif", "GIF"), ("bmp", "BMP"), ("tiff", "TIFF"), ("ico", "ICO, a favicon")]);
        out.push(action("img.convert", "Convert", "Save as another kind of picture", "convert", vec![list("format", "Save as", "jpg", &formats)]));
        out.push(action(
            "img.resize",
            "Resize",
            "Make the picture smaller on screen",
            "resize",
            vec![choice("size", "Size", "1080", &[("1920", "1920"), ("1080", "1080"), ("half", "Half"), ("quarter", "Quarter")])],
        ));
        out.push(action(
            "img.crop",
            "Crop",
            "Cut to a shape, keeping the middle",
            "crop",
            vec![choice("shape", "Shape", "1:1", &[("1:1", "1:1"), ("4:5", "4:5"), ("16:9", "16:9"), ("9:16", "9:16")])],
        ));
        if one {
            out.push(action("wb.photo", "Edit", "Crop, turn and change the light and colour", "edit", vec![]));
            out.push(action("wb.frame", "Frame", "Put it on a nice background", "frame", vec![]));
        }
        out.push(action("img.pdf", "Make PDF", if n > 1 { "Put them in one PDF" } else { "Put it in a PDF" }, "pdf", vec![]));
        out.push(action(
            "img.turn",
            "Rotate",
            "Turn or flip the picture",
            "rotate",
            vec![choice("turn", "Turn", "90", &[("90", "Right"), ("270", "Left"), ("180", "Upside down"), ("flip-h", "Mirror"), ("flip-v", "Flip")])],
        ));
        out.push(action("img.strip", "Strip info", "Remove location and camera data", "strip", vec![]));
        if native::can_ocr() {
            out.push(action("img.text", "Copy text", "Read the words in the picture", "text", vec![]));
        }
    } else if all(Kind::Svg) {
        out.push(action(
            "svg.png",
            "To PNG",
            "Draw it as a picture",
            "images",
            vec![choice("size", "Size", "1024", &[("original", "As it is"), ("512", "512"), ("1024", "1024"), ("2048", "2048")])],
        ));
        out.push(action(
            "img.convert",
            "Convert",
            "Draw it as another kind of picture",
            "convert",
            vec![list("format", "Save as", "jpg", &[("jpg", "JPG"), ("webp", "WebP"), ("gif", "GIF"), ("bmp", "BMP"), ("tiff", "TIFF"), ("ico", "ICO, a favicon")])],
        ));
        out.push(action("img.pdf", "Make PDF", if n > 1 { "Put them in one PDF" } else { "Put it in a PDF" }, "pdf", vec![]));
    } else if all(Kind::Csv) && one {
        out.push(action("csv.xlsx", "To Excel", "Save as a spreadsheet", "sheet", vec![]));
        push_data(&mut out, &items[0]);
    } else if all(Kind::Json) && one {
        out.push(action("json.format", "Format", "Lay it out so it is easy to read", "braces", vec![]));
        push_data(&mut out, &items[0]);
    } else if (all(Kind::Yaml) || all(Kind::Xml)) && one {
        push_data(&mut out, &items[0]);
    } else if (all(Kind::Text) || all(Kind::Html)) && one {
        push_docs(&mut out, &items[0]);
    } else if all(Kind::Markdown) && one {
        out.push(action("md.pdf", "To PDF", "Lay it out as a PDF", "pdf", vec![]));
        out.push(action("md.html", "To web page", "Save as a web page", "code", vec![]));
        out.push(action("docs.txt", "To text", "Save the words without the marks", "textfile", vec![]));
    } else if all(Kind::Video) && one && media::available() {
        let trim = || {
            vec![
                OptSpec::Text { id: "start", label: "Start", placeholder: "0:00", hint: "Where to start, such as 0:05. Empty for the beginning", secret: false, optional: true },
                OptSpec::Text { id: "end", label: "End", placeholder: "0:30", hint: "Where to stop, such as 1:30. Empty for the end", secret: false, optional: true },
            ]
        };
        out.push(action("vid.shrink", "Shrink", "Make the file smaller", "shrink", vec![choice("level", "How small", "small", &[("small", "Small"), ("smaller", "Smallest")])]));
        out.push(action("vid.mp4", "To MP4", "Save as an MP4 that plays anywhere", "video", vec![]));
        out.push(action("vid.trim", "Trim", "Keep one part of it", "trim", trim()));
        out.push(action("vid.gif", "To GIF", "Make a GIF of the first seconds", "gif", vec![choice("size", "No bigger than", "10", &[("5", "5 MB"), ("10", "10 MB"), ("25", "25 MB")])]));
        out.push(action("vid.audio", "Get sound", "Save the sound on its own", "audio", vec![choice("format", "Save as", "m4a", &[("mp3", "MP3"), ("m4a", "M4A"), ("wav", "WAV")])]));
    } else if all(Kind::Audio) && one && media::available() {
        out.push(action("aud.convert", "Convert", "Save as another kind of sound file", "convert", vec![choice("format", "Save as", "mp3", &[("mp3", "MP3"), ("m4a", "M4A"), ("wav", "WAV"), ("flac", "FLAC")])]));
        out.push(action(
            "aud.trim",
            "Trim",
            "Keep one part of it",
            "trim",
            vec![
                OptSpec::Text { id: "start", label: "Start", placeholder: "0:00", hint: "Where to start, such as 0:05. Empty for the beginning", secret: false, optional: true },
                OptSpec::Text { id: "end", label: "End", placeholder: "0:30", hint: "Where to stop, such as 1:30. Empty for the end", secret: false, optional: true },
            ],
        ));
    } else if all(Kind::Folder) && one {
        out.push(action("folder.zip", "Zip it", "Pack the folder into one zip file", "zip", vec![]));
        out.push(action("folder.space", "Space used", "See the biggest things inside", "space", vec![]));
        out.push(action("folder.dupes", "Duplicates", "Find files that are exact copies", "dupes", vec![]));
    } else if (all(Kind::Word) || all(Kind::Slides) || all(Kind::Sheet)) && one {
        let kind = items[0].office;
        out.push(action("doc.pdf", "To PDF", "Make a PDF of it, here on this computer", "pdf", vec![]));
        if let Some(k) = kind.filter(|k| k.built_in()) {
            if let Some(app) = office_exact::exact_available_for(k) {
                out.push(action("doc.exact", "Exact PDF", if app == "LibreOffice" { "A PDF that looks just like it, made with LibreOffice" } else { "A PDF that looks just like it, made with Microsoft Office" }, "pdf", vec![]));
            }
        }
        if kind == Some(office::OfficeKind::Docx) {
            out.push(action("doc.txt", "Text", "Save the words as a text file", "textfile", vec![]));
            out.push(action("doc.md", "Markdown", "Save it as Markdown, pictures in a folder", "code", vec![]));
            out.push(action("doc.html", "Web page", "Save it as one web page", "code", vec![]));
        }
        if all(Kind::Sheet) {
            push_data(&mut out, &items[0]);
        }
    } else if all(Kind::Zip) && one {
        out.push(action("zip.unzip", "Unzip here", "Unpack into a new folder", "unzip", vec![]));
    } else if all(Kind::Archive) && one {
        out.push(action("archive.open", "Open here", "Unpack into a new folder", "unzip", vec![]));
    }

    // For anything: a card about the file, zip (unless that is already offered or it is a zip),
    // checksum, copy path.
    let has_folder = items.iter().any(|i| i.kind == Kind::Folder);
    if one && !has_folder {
        out.push(action("any.info", "File info", "What it really is, its size, dates and fingerprints", "info", vec![]));
    }
    if !out.iter().any(|a| a.id == "folder.zip") && !(all(Kind::Zip) && one) {
        out.push(action("any.zip", "Zip", if n > 1 { "Pack them into one zip file" } else { "Pack it into a zip file" }, "zip", vec![]));
    }
    if !has_folder {
        out.push(action(
            "any.checksum",
            "Checksum",
            "A fingerprint to check the file is intact",
            "checksum",
            vec![choice("algo", "Kind", "sha256", &[("sha256", "SHA-256"), ("sha1", "SHA-1"), ("md5", "MD5")])],
        ));
    }
    out.push(action("any.copy_path", "Copy path", if n > 1 { "Copy where they are" } else { "Copy where it is" }, "path", vec![]));
    // Last, so it waits behind More when there is plenty else.
    if !(all(Kind::Zip) || all(Kind::Archive)) || n > 1 {
        out.push(action("any.targz", "Make .tar.gz", if n > 1 { "Pack them into one .tar.gz file" } else { "Pack it into a .tar.gz file" }, "zip", vec![]));
    }

    if let Some(first) = out.first_mut() {
        first.primary = true;
    }
    out
}

/// "Convert" for tables and data, with the kinds that make sense for this file.
fn push_data(out: &mut Vec<Action>, item: &Item) {
    if let Some(kind) = data::kind_of(Path::new(&item.path)) {
        let targets = data::targets_for(kind);
        if let Some(first) = targets.first() {
            out.push(action("data.convert", "Convert", "Save as another kind of table or data", "convert", vec![list("to", "Save as", first.0, targets)]));
        }
    }
}

/// To PDF and the other kinds of document, for text and web pages.
fn push_docs(out: &mut Vec<Action>, item: &Item) {
    let Some(kind) = docs::kind_of(Path::new(&item.path)) else { return };
    let targets = docs::targets_for(kind);
    if targets.iter().any(|t| t.0 == "pdf") {
        out.push(action("docs.pdf", "To PDF", "Lay it out as a PDF", "pdf", vec![]));
    }
    let rest: Vec<(&'static str, &'static str)> = targets.iter().copied().filter(|t| t.0 != "pdf").collect();
    if let Some(first) = rest.first() {
        out.push(action("docs.convert", "Convert", "Save as another kind of document", "convert", vec![list("to", "Save as", first.0, &rest)]));
    }
}

// ---------- Run ----------

/// Do one action. Inputs are never changed.
/// Things made from a few words, with no file fed: the Make page of the actions circle.
pub fn make_actions() -> Vec<Action> {
    let mut out = vec![
        action("make.qr", "QR code", "A QR code of a link or some text", "qr", vec![OptSpec::Text { id: "text", label: "Link or text", placeholder: "https://", hint: "Leave it empty to use what you copied", secret: false, optional: true }]),
        action(
            "make.password",
            "Password",
            "A strong password, copied and kept nowhere",
            "key",
            vec![choice("length", "How long", "20", &[("12", "12"), ("16", "16"), ("20", "20"), ("32", "32")]), choice("kind", "Made of", "all", &[("all", "All signs"), ("plain", "No signs"), ("pin", "Numbers")])],
        ),
    ];
    // Reading a dot of the screen is Windows only for now (`native::cursor_dot`).
    if native::can_pick_colour() {
        out.push(action("make.colour", "Colour pick", "Point at a colour on the screen and hold still", "pipette", vec![]));
    }
    out
}

pub fn run(action: &str, inputs: &[PathBuf], options: &Value, ctx: &Ctx) -> Res<Outcome> {
    match action {
        "make.qr" => return make::qr(opt(options, "text", ""), ctx),
        "make.password" => return make::password(opt(options, "length", "20"), opt(options, "kind", "all"), ctx),
        "make.colour" => return make::pick_colour(ctx),
        _ => {}
    }
    if inputs.is_empty() {
        return fail("There is nothing to work on.");
    }
    for p in inputs {
        if !p.exists() {
            return fail("I cannot find that file any more.");
        }
    }
    ctx.tick(0.0, "")?;
    match action {
        "pdf.merge" => pdf::merge(inputs, opt(options, "order", "name"), None, ctx),
        "pdf.merge_shrink" => pdf::merge(inputs, opt(options, "order", "name"), Some(opt(options, "level", "balanced")), ctx),
        "pdf.shrink" => pdf::shrink(&inputs[0], opt(options, "level", "balanced"), ctx),
        "pdf.split" => pdf::split(&inputs[0], ctx),
        "pdf.pick" => pdf::pick(&inputs[0], opt(options, "pages", ""), ctx),
        "pdf.rotate" => pdf::rotate(&inputs[0], opt(options, "turn", "90"), ctx),
        "pdf.images" => native::pdf_to_images(&inputs[0], opt(options, "format", "png"), ctx),
        "pdf.text" => pdf::copy_text(&inputs[0], ctx),
        "pdf.protect" => pdf_more::protect(&inputs[0], opt(options, "password", ""), ctx),
        "pdf.unlock" => pdf_more::unlock(&inputs[0], opt(options, "password", ""), ctx),
        "pdf.watermark" => pdf_more::watermark(&inputs[0], opt(options, "text", ""), ctx),
        "pdf.numbers" => pdf_more::page_numbers(&inputs[0], opt(options, "where", "bottom"), ctx),
        "pdf.delete" => pdf_more::delete_pages(&inputs[0], opt(options, "pages", ""), ctx),
        "img.shrink" => images::shrink(inputs, opt(options, "level", "balanced"), ctx),
        "img.convert" => images::convert(inputs, opt(options, "format", "jpg"), ctx),
        "img.resize" => images::resize(inputs, opt(options, "size", "1080"), ctx),
        "img.strip" => images::strip(inputs, ctx),
        "img.pdf" => pdf::from_images(inputs, ctx),
        "img.text" => native::images_to_text(inputs, ctx),
        "img.crop" => pictures::crop(inputs, opt(options, "shape", "1:1"), ctx),
        "img.turn" => pictures::turn(inputs, opt(options, "turn", "90"), ctx),
        "svg.png" => pictures::svg_to_png(inputs, opt(options, "size", "1024"), ctx),
        "csv.xlsx" => tables::csv_to_xlsx(&inputs[0], ctx),
        "csv.json" => tables::csv_to_json(&inputs[0], ctx),
        "json.format" => tables::json_format(&inputs[0], ctx),
        "json.csv" => tables::json_to_csv(&inputs[0], ctx),
        "vid.shrink" => media::shrink_video(&inputs[0], opt(options, "level", "small"), ctx),
        "vid.mp4" => media::to_mp4(&inputs[0], ctx),
        "vid.trim" => media::trim_video(&inputs[0], opt(options, "start", ""), opt(options, "end", ""), ctx),
        "vid.gif" => media::to_gif(&inputs[0], opt(options, "size", "10"), ctx),
        "vid.audio" => media::to_audio(&inputs[0], opt(options, "format", "m4a"), ctx),
        "aud.convert" => media::to_audio(&inputs[0], opt(options, "format", "mp3"), ctx),
        "aud.trim" => media::trim_audio(&inputs[0], opt(options, "start", ""), opt(options, "end", ""), ctx),
        "doc.pdf" => office::to_pdf(&inputs[0], ctx),
        "docs.pdf" => docs::convert(&inputs[0], "pdf", ctx),
        "docs.txt" => docs::convert(&inputs[0], "txt", ctx),
        "docs.convert" => docs::convert(&inputs[0], opt(options, "to", "md"), ctx),
        "data.convert" => data::convert(&inputs[0], opt(options, "to", "json"), ctx),
        "archive.open" => archive::open(&inputs[0], ctx),
        "any.targz" => archive::make_tar_gz(inputs, ctx),
        "doc.exact" => office_exact::exact_pdf(&inputs[0], ctx),
        "doc.txt" => office_docx::docx_to_text(&inputs[0], ctx),
        "doc.md" => office_docx::docx_to_markdown(&inputs[0], ctx),
        "doc.html" => office_docx::docx_to_html(&inputs[0], ctx),
        "md.pdf" => markdown::to_pdf(&inputs[0], ctx),
        "md.html" => markdown::to_html(&inputs[0], ctx),
        "any.info" => info::card(&inputs[0], ctx),
        "folder.zip" | "any.zip" => folder::zip(inputs, ctx),
        "zip.unzip" => folder::unzip(&inputs[0], ctx),
        "folder.space" => folder::space(&inputs[0], ctx),
        "folder.dupes" => folder::duplicates(&inputs[0], ctx),
        "any.checksum" => hash::checksum(inputs, opt(options, "algo", "sha256"), ctx),
        "any.copy_path" => Ok(Outcome {
            text: Some(inputs.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n")),
            note: Some(if inputs.len() == 1 { "Path copied".into() } else { format!("{} paths copied", inputs.len()) }),
            ..Default::default()
        }),
        _ => fail("I do not know how to do that yet."),
    }
}

/// Refuse files that are too big for the heavy actions.
pub fn check_size(path: &Path) -> Res<u64> {
    let len = std::fs::metadata(path)?.len();
    if len > MAX_HEAVY_BYTES {
        return fail("That file is bigger than 2 GB. That is too much for me.");
    }
    Ok(len)
}

#[cfg(test)]
pub mod testing {
    //! Helpers shared by the tests of the feed modules.
    use super::*;
    use std::sync::atomic::AtomicU32;

    static N: AtomicU32 = AtomicU32::new(0);

    /// A fresh empty folder under the OS temp folder, removed when dropped.
    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new(tag: &str) -> Self {
            let n = N.fetch_add(1, Ordering::SeqCst);
            let dir = std::env::temp_dir().join(format!("hatchling-feed-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        pub fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Run an action with no cancel and no progress listener.
    pub fn run_now(action: &str, inputs: &[PathBuf], options: Value) -> Res<Outcome> {
        let cancel = AtomicBool::new(false);
        let progress = |_: f32, _: &str| {};
        run(action, inputs, &options, &Ctx { cancel: &cancel, progress: &progress, out_dir: None })
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;
    use serde_json::json;

    #[test]
    fn sizes_read_well() {
        assert_eq!(human_size(0), "0 bytes");
        assert_eq!(human_size(1023), "1023 bytes");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(250 * 1024 * 1024), "250 MB");
    }

    #[test]
    fn actions_follow_what_was_fed() {
        let item = |kind, pages| Item { path: "x".into(), name: "x".into(), kind, size: 1, pages, width: None, height: None, locked: false, office: None };
        let ids = |items: &[Item]| actions_for(items).iter().map(|a| a.id).collect::<Vec<_>>();

        let one_pdf = ids(&[item(Kind::Pdf, Some(4))]);
        assert_eq!(one_pdf[0], "pdf.shrink");
        assert!(one_pdf.contains(&"pdf.split") && one_pdf.contains(&"pdf.pick") && one_pdf.contains(&"pdf.rotate"));

        let single_page = ids(&[item(Kind::Pdf, Some(1))]);
        assert!(!single_page.contains(&"pdf.split"), "nothing to split in a one page PDF");

        let two_pdfs = ids(&[item(Kind::Pdf, None), item(Kind::Pdf, None)]);
        assert_eq!(two_pdfs[0], "pdf.merge");
        assert!(!two_pdfs.contains(&"pdf.split"));

        let pictures = ids(&[item(Kind::Image, None), item(Kind::Image, None)]);
        assert_eq!(pictures[0], "img.shrink");
        assert!(pictures.contains(&"img.convert") && pictures.contains(&"img.pdf") && pictures.contains(&"img.strip"));

        let folder = ids(&[item(Kind::Folder, None)]);
        assert_eq!(folder[0], "folder.zip");
        assert!(folder.contains(&"folder.dupes") && folder.contains(&"folder.space"));
        assert!(!folder.contains(&"any.checksum"));

        assert_eq!(ids(&[item(Kind::Zip, None)])[0], "zip.unzip");
        let mixed = ids(&[item(Kind::Pdf, None), item(Kind::Image, None)]);
        assert_eq!(mixed, vec!["any.zip", "any.checksum", "any.copy_path", "any.targz"]);

        // The second helping.
        for id in ["pdf.protect", "pdf.watermark", "pdf.numbers", "pdf.delete", "any.info"] {
            assert!(one_pdf.contains(&id), "{id}");
        }
        assert!(!single_page.contains(&"pdf.delete"));
        let locked = ids(&[Item { locked: true, ..item(Kind::Pdf, None) }]);
        assert_eq!(locked[0], "pdf.unlock");
        assert!(!locked.contains(&"pdf.shrink"));
        let picture = ids(&[item(Kind::Image, None)]);
        for id in ["img.crop", "img.turn", "img.pdf"] {
            assert!(picture.contains(&id), "{id}");
        }
        assert!(!pictures.contains(&"wb.photo"), "one picture at a time");
        assert_eq!(ids(&[item(Kind::Svg, None)])[0], "svg.png");
        assert_eq!(ids(&[item(Kind::Csv, None)])[0], "csv.xlsx");
        assert_eq!(ids(&[item(Kind::Json, None)])[0], "json.format");
        assert_eq!(ids(&[item(Kind::Markdown, None)])[..2], ["md.pdf", "md.html"]);
        // Labels stay short enough for a round button.
        for kind in [Kind::Pdf, Kind::Image, Kind::Svg, Kind::Csv, Kind::Json, Kind::Markdown, Kind::Folder, Kind::Zip, Kind::Video, Kind::Audio, Kind::Text, Kind::Other] {
            for a in actions_for(&[item(kind, Some(3))]) {
                assert!(a.label.chars().count() <= 12, "{} is too long", a.label);
                assert!(!a.hint.contains('\u{2014}') && !a.hint.contains("n't"), "{}", a.hint);
            }
        }

        for set in [&one_pdf, &two_pdfs, &pictures, &folder, &mixed] {
            assert!(!set.is_empty());
        }
        assert!(actions_for(&[item(Kind::Pdf, Some(4))])[0].primary);
        assert_eq!(actions_for(&[item(Kind::Pdf, Some(4))]).iter().filter(|a| a.primary).count(), 1);
    }

    #[test]
    fn unknown_action_and_missing_file_fail_plainly() {
        let dir = TempDir::new("run");
        let f = dir.path("a.txt");
        std::fs::write(&f, "hello").unwrap();
        assert!(matches!(run_now("nope", &[f.clone()], json!({})), Err(Fail::Msg(_))));
        assert_eq!(run_now("any.checksum", &[dir.path("gone.txt")], json!({})).unwrap_err(), Fail::Msg("I cannot find that file any more.".into()));
        let out = run_now("any.copy_path", &[f.clone()], json!({})).unwrap();
        assert_eq!(out.text.unwrap(), f.display().to_string());
    }

    #[test]
    fn cancel_stops_before_work() {
        let dir = TempDir::new("cancel");
        let f = dir.path("a.txt");
        std::fs::write(&f, "hello").unwrap();
        let cancel = AtomicBool::new(true);
        let progress = |_: f32, _: &str| {};
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        assert_eq!(run("any.zip", &[f], &json!({}), &ctx).unwrap_err(), Fail::Cancelled);
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1, "nothing was written");
    }

    #[test]
    fn inspect_sniffs_content_not_names() {
        let dir = TempDir::new("inspect");
        // A PNG that calls itself a text file, and a folder.
        let png = dir.path("notes.txt");
        image::RgbImage::from_pixel(8, 6, image::Rgb([200, 30, 30])).save_with_format(&png, image::ImageFormat::Png).unwrap();
        let sub = dir.path("stuff");
        std::fs::create_dir_all(&sub).unwrap();
        let got = inspect(&[png.clone()]);
        assert_eq!(got.items[0].kind, Kind::Image);
        assert_eq!((got.items[0].width, got.items[0].height), (Some(8), Some(6)));
        assert_eq!(got.summary, "notes.txt");
        let got = inspect(&[sub, dir.path("missing")]);
        assert_eq!(got.items.len(), 1);
        assert_eq!(got.items[0].kind, Kind::Folder);
    }
}
