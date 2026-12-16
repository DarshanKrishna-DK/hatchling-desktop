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

pub mod folder;
pub mod hash;
pub mod images;
pub mod jobs;
pub mod meta;
pub mod naming;
pub mod native;
pub mod pdf;
pub mod sniff;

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
    Text,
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
    Choice { id: &'static str, label: &'static str, choices: Vec<Choice>, default: &'static str },
    Text { id: &'static str, label: &'static str, placeholder: &'static str, hint: &'static str },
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
        let kind = if md.is_dir() { Kind::Folder } else { sniff::kind_of(path) };
        let mut item = Item {
            path: path.display().to_string(),
            name: file_name(path),
            kind,
            size: if md.is_dir() { 0 } else { md.len() },
            pages: None,
            width: None,
            height: None,
        };
        if i < DETAIL_LIMIT {
            match kind {
                Kind::Pdf => item.pages = pdf::page_count(path),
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
    OptSpec::Choice {
        id,
        label,
        default,
        choices: choices.iter().map(|(value, label)| Choice { value, label }).collect(),
    }
}

fn level() -> OptSpec {
    choice("level", "How small", "balanced", &[("light", "Light"), ("balanced", "Balanced"), ("small", "Smallest")])
}

fn action(id: &'static str, label: &'static str, hint: &'static str, icon: &'static str, options: Vec<OptSpec>) -> Action {
    Action { id, label, hint, icon, options, primary: false }
}

/// The actions for what was fed, the best one first.
pub fn actions_for(items: &[Item]) -> Vec<Action> {
    if items.is_empty() {
        return Vec::new();
    }
    let n = items.len();
    let all = |k: Kind| items.iter().all(|i| i.kind == k);
    let mut out: Vec<Action> = Vec::new();

    if all(Kind::Pdf) && n >= 2 {
        let order = choice("order", "Order", "name", &[("name", "By name"), ("fed", "As dropped")]);
        out.push(action("pdf.merge", "Merge", "Join them into one PDF", "merge", vec![order.clone()]));
        out.push(action("pdf.merge_shrink", "Merge and shrink", "Join them and make the result smaller", "shrink", vec![order, level()]));
    } else if all(Kind::Pdf) {
        let many_pages = items[0].pages.map(|p| p > 1).unwrap_or(true);
        out.push(action("pdf.shrink", "Shrink", "Make the PDF smaller", "shrink", vec![level()]));
        if many_pages {
            out.push(action("pdf.split", "Split", "One PDF for each page", "split", vec![]));
            out.push(action(
                "pdf.pick",
                "Pick pages",
                "Keep only the pages you name",
                "pages",
                vec![OptSpec::Text { id: "pages", label: "Pages", placeholder: "1-3, 7", hint: "Such as 1-3, 7" }],
            ));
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
    } else if all(Kind::Image) {
        out.push(action("img.shrink", "Shrink", "Make the file smaller", "shrink", vec![level()]));
        out.push(action(
            "img.convert",
            "Convert",
            "Save as another kind of picture",
            "convert",
            vec![choice("format", "Save as", "jpg", &[("png", "PNG"), ("jpg", "JPG"), ("webp", "WebP")])],
        ));
        out.push(action(
            "img.resize",
            "Resize",
            "Make the picture smaller on screen",
            "resize",
            vec![choice("size", "Size", "1080", &[("1920", "1920"), ("1080", "1080"), ("half", "Half"), ("quarter", "Quarter")])],
        ));
        out.push(action("img.strip", "Strip info", "Remove location and camera data", "strip", vec![]));
        out.push(action("img.pdf", "Make PDF", if n > 1 { "Put them in one PDF" } else { "Put it in a PDF" }, "pdf", vec![]));
        if native::can_ocr() {
            out.push(action("img.text", "Copy text", "Read the words in the picture", "text", vec![]));
        }
    } else if all(Kind::Folder) && n == 1 {
        out.push(action("folder.zip", "Zip it", "Pack the folder into one zip file", "zip", vec![]));
        out.push(action("folder.space", "What takes space", "See the biggest things inside", "space", vec![]));
        out.push(action("folder.dupes", "Find duplicates", "Find files that are exact copies", "dupes", vec![]));
    } else if all(Kind::Zip) && n == 1 {
        out.push(action("zip.unzip", "Unzip here", "Unpack into a new folder", "unzip", vec![]));
    }

    // For anything: zip (unless that is already offered or it is a zip), checksum, copy path.
    let has_folder = items.iter().any(|i| i.kind == Kind::Folder);
    if !out.iter().any(|a| a.id == "folder.zip") && !(all(Kind::Zip) && n == 1) {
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

    if let Some(first) = out.first_mut() {
        first.primary = true;
    }
    out
}

// ---------- Run ----------

/// Do one action. Inputs are never changed.
pub fn run(action: &str, inputs: &[PathBuf], options: &Value, ctx: &Ctx) -> Res<Outcome> {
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
        "img.shrink" => images::shrink(inputs, opt(options, "level", "balanced"), ctx),
        "img.convert" => images::convert(inputs, opt(options, "format", "jpg"), ctx),
        "img.resize" => images::resize(inputs, opt(options, "size", "1080"), ctx),
        "img.strip" => images::strip(inputs, ctx),
        "img.pdf" => pdf::from_images(inputs, ctx),
        "img.text" => native::images_to_text(inputs, ctx),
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
        let item = |kind, pages| Item { path: "x".into(), name: "x".into(), kind, size: 1, pages, width: None, height: None };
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
        assert_eq!(mixed, vec!["any.zip", "any.checksum", "any.copy_path"]);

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
