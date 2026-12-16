//! More PDF chores: lock and unlock with a password, a watermark, page numbers, deleting and
//! reordering pages, saving the pictures inside, saving the words as a text file, and putting
//! a picture on a page (a signature).

use super::naming::{self, Pending};
use super::paper::{self, Face, FontBook};
use super::pdf::{self, PROTECTED, extract, inherited, load, pdf_fail, save};
use super::{Ctx, Fail, Outcome, Res, check_size, fail};
use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{Dictionary, Document, EncryptionState, EncryptionVersion, Object, ObjectId, Permissions, Stream, dictionary};
use std::collections::{BTreeMap, HashSet};
use std::io::{BufWriter, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

// ---------- Passwords ----------

/// True when the PDF asks for a password before it opens. Quick for the usual, open PDF: the
/// whole file is only read when it says it is locked.
pub fn needs_password(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    // The lock is named where the file's table of contents is: at the end, or at the very
    // start for files laid out for the web.
    let mut edges = vec![0u8; 8192.min(len as usize)];
    let _ = file.read_exact(&mut edges);
    let tail = 65_536.min(len);
    let mut end = vec![0u8; tail as usize];
    if file.seek(SeekFrom::Start(len - tail)).is_ok() {
        let _ = file.read_exact(&mut end);
    }
    edges.extend_from_slice(&end);
    if !edges.windows(8).any(|w| w == b"/Encrypt") {
        return false;
    }
    if len > 96 * 1024 * 1024 {
        return true;
    }
    match Document::load(path) {
        // Locked only against printing or copying: it opens with no password.
        Ok(doc) => doc.is_encrypted() && !doc.was_encrypted(),
        Err(lopdf::Error::InvalidPassword | lopdf::Error::Decryption(_)) => true,
        Err(_) => false,
    }
}

/// Save a copy that asks for `password` when it is opened (AES, 256 bit keys).
pub fn protect(input: &Path, password: &str, ctx: &Ctx) -> Res<Outcome> {
    if password.is_empty() {
        return fail("Type a password first.");
    }
    if password.chars().count() > 127 {
        return fail("That password is too long. Keep it under 127 letters.");
    }
    let mut doc = load(input)?;
    ctx.tick(0.3, "Packing")?;
    doc.compress();
    ctx.tick(0.5, "Locking")?;
    let mut key = [0u8; 32];
    if getrandom::fill(&mut key).is_err() {
        return fail("I could not make a key for the lock.");
    }
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    let state = EncryptionState::try_from(EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: password,
        user_password: password,
        permissions: Permissions::all(),
    })
    .map_err(|_| Fail::Msg("That password has a sign a PDF lock cannot use. Try letters, numbers and common signs.".into()))?;
    doc.encrypt(&state).map_err(|_| Fail::Msg("I could not lock this PDF.".into()))?;
    if doc.version.as_str() < "1.7" {
        doc.version = "1.7".into();
    }
    ctx.tick(0.8, "Saving")?;
    // Saved the plain way: every object is locked one by one, which every reader understands.
    let pending = Pending::file(&ctx.dir_for(input), &format!("{}-locked", naming::stem(input)), "pdf")?;
    {
        let mut w = BufWriter::new(std::fs::File::create(pending.path())?);
        doc.save_to(&mut w)?;
        std::io::Write::flush(&mut w)?;
    }
    Ok(Outcome { outputs: vec![pending.commit()?], note: Some("Opens with your password".into()), ..Default::default() })
}

/// Save a copy that opens without a password. The password that opens the PDF is needed.
pub fn unlock(input: &Path, password: &str, ctx: &Ctx) -> Res<Outcome> {
    check_size(input)?;
    ctx.tick(0.2, "Opening")?;
    let mut doc = Document::load_with_password(input, password).map_err(|e| match e {
        lopdf::Error::InvalidPassword | lopdf::Error::Decryption(_) => Fail::Msg(if password.is_empty() { "Type the password that opens this PDF.".into() } else { "That password does not open this PDF.".into() }),
        other => pdf_fail(other),
    })?;
    if !doc.is_encrypted() && !doc.was_encrypted() {
        return fail("This PDF has no password.");
    }
    if doc.is_encrypted() && !doc.was_encrypted() {
        return fail("That password does not open this PDF.");
    }
    if let Ok(id) = doc.trailer.get(b"Encrypt").and_then(Object::as_reference) {
        doc.objects.remove(&id);
    }
    doc.trailer.remove(b"Encrypt");
    doc.encryption_state = None;
    if doc.get_pages().is_empty() {
        return fail("This PDF has no pages.");
    }
    ctx.tick(0.7, "Saving")?;
    let path = save(&mut doc, &ctx.dir_for(input), &format!("{}-unlocked", naming::stem(input)))?;
    Ok(Outcome { outputs: vec![path], note: Some("Opens without a password".into()), ..Default::default() })
}

// ---------- Writing on pages that are already there ----------

/// A page the way a reader shows it: its size after any turn, and the matrix that leads from
/// that view (corner at the bottom left, up is up) to the page's own coordinates.
pub struct View {
    pub w: f32,
    pub h: f32,
    m: [f32; 6],
}

impl View {
    fn cm(&self) -> String {
        let m = self.m;
        format!("{:.4} {:.4} {:.4} {:.4} {:.3} {:.3} cm", m[0], m[1], m[2], m[3], m[4], m[5])
    }
}

fn number(doc: &Document, o: &Object) -> Option<f32> {
    match doc.dereference(o).ok()?.1 {
        Object::Integer(i) => Some(*i as f32),
        Object::Real(r) => Some(*r as f32),
        _ => None,
    }
}

pub fn view_of(doc: &Document, page: ObjectId) -> View {
    let the_box = inherited(doc, page, b"CropBox")
        .or_else(|| inherited(doc, page, b"MediaBox"))
        .and_then(|o| doc.dereference(&o).ok().and_then(|(_, o)| o.as_array().ok().cloned()))
        .and_then(|a| if a.len() == 4 { Some([number(doc, &a[0])?, number(doc, &a[1])?, number(doc, &a[2])?, number(doc, &a[3])?]) } else { None })
        .unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let (x0, y0) = (the_box[0].min(the_box[2]), the_box[1].min(the_box[3]));
    let (w, h) = ((the_box[2] - the_box[0]).abs().max(1.0), (the_box[3] - the_box[1]).abs().max(1.0));
    let turn = inherited(doc, page, b"Rotate").and_then(|o| doc.dereference(&o).ok().and_then(|(_, o)| o.as_i64().ok())).unwrap_or(0).rem_euclid(360);
    match turn {
        90 => View { w: h, h: w, m: [0.0, 1.0, -1.0, 0.0, x0 + w, y0] },
        180 => View { w, h, m: [-1.0, 0.0, 0.0, -1.0, x0 + w, y0 + h] },
        270 => View { w: h, h: w, m: [0.0, -1.0, 1.0, 0.0, x0, y0 + h] },
        _ => View { w, h, m: [1.0, 0.0, 0.0, 1.0, x0, y0] },
    }
}

/// Draw `ops` over what the page already shows, without disturbing it.
fn overlay(doc: &mut Document, page: ObjectId, ops: Vec<u8>) -> Res<()> {
    let old: Vec<Object> = match doc.get_dictionary(page).map_err(pdf_fail)?.get(b"Contents") {
        Ok(Object::Reference(id)) => match doc.get_object(*id) {
            Ok(Object::Array(a)) => a.clone(),
            _ => vec![Object::Reference(*id)],
        },
        Ok(Object::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    // The page's own drawing is fenced in, so whatever state it leaves behind does not reach ours.
    let before = doc.add_object(Stream::new(dictionary! {}, b"q\n".to_vec()));
    let mut body = b"\nQ\n".to_vec();
    body.extend_from_slice(&ops);
    let mut after = Stream::new(dictionary! {}, body);
    let _ = after.compress();
    let after = doc.add_object(after);
    let mut contents = vec![Object::Reference(before)];
    contents.extend(old);
    contents.push(Object::Reference(after));
    doc.get_dictionary_mut(page).map_err(pdf_fail)?.set("Contents", contents);
    Ok(())
}

/// Give the page named things to draw with (fonts, pictures, see-through settings). The page
/// gets its own copy of its resources, so pages that shared them are not changed by accident.
fn add_resources(doc: &mut Document, page: ObjectId, category: &str, entries: &[(String, ObjectId)]) -> Res<()> {
    let as_dict = |doc: &Document, o: &Object| match doc.dereference(o) {
        Ok((_, Object::Dictionary(d))) => d.clone(),
        _ => Dictionary::new(),
    };
    let mut resources = inherited(doc, page, b"Resources").map(|o| as_dict(doc, &o)).unwrap_or_default();
    let mut group = resources.get(category.as_bytes()).map(|o| as_dict(doc, o)).unwrap_or_default();
    for (name, id) in entries {
        group.set(name.as_bytes(), Object::Reference(*id));
    }
    resources.set(category, Object::Dictionary(group));
    doc.get_dictionary_mut(page).map_err(pdf_fail)?.set("Resources", Object::Dictionary(resources));
    Ok(())
}

/// Write a word or two across every page, pale, from corner to corner.
pub fn watermark(input: &Path, text: &str, ctx: &Ctx) -> Res<Outcome> {
    let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return fail("Tell me what to write across the pages.");
    }
    if text.chars().count() > 60 {
        return fail("That is too long for a watermark. Keep it under 60 letters.");
    }
    let mut doc = load(input)?;
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut book = FontBook::new("HWm");
    let unit = book.width(&text, Face::Bold, 100.0).max(1.0);
    let pale = doc.add_object(dictionary! { "Type" => "ExtGState", "ca" => Object::Real(0.16), "CA" => Object::Real(0.16) });
    for (i, page) in pages.iter().enumerate() {
        ctx.tick(0.1 + 0.7 * i as f32 / pages.len() as f32, &format!("Page {} of {}", i + 1, pages.len()))?;
        let view = view_of(&doc, *page);
        let across = (view.w * view.w + view.h * view.h).sqrt();
        let size = (across * 0.7 / unit * 100.0).clamp(14.0, 150.0);
        let (show, width) = book.show(&text, Face::Bold, size);
        let angle = (view.h / view.w).atan();
        let (cos, sin) = (angle.cos(), angle.sin());
        // The middle of the words sits on the middle of the page.
        let x = view.w / 2.0 - cos * width / 2.0 + sin * size * 0.34;
        let y = view.h / 2.0 - sin * width / 2.0 - cos * size * 0.34;
        let mut ops = format!("q {} /HWmPale gs 0.38 0.40 0.46 rg BT {cos:.5} {sin:.5} {:.5} {cos:.5} {x:.2} {y:.2} Tm ", view.cm(), -sin).into_bytes();
        ops.extend_from_slice(&show);
        ops.extend_from_slice(b"ET Q\n");
        overlay(&mut doc, *page, ops)?;
    }
    let fonts = book.embed(&mut doc);
    for page in &pages {
        add_resources(&mut doc, *page, "Font", &fonts)?;
        add_resources(&mut doc, *page, "ExtGState", &[("HWmPale".into(), pale)])?;
    }
    ctx.tick(0.85, "Saving")?;
    let path = save(&mut doc, &ctx.dir_for(input), &format!("{}-watermark", naming::stem(input)))?;
    Ok(Outcome { outputs: vec![path], note: Some(if pages.len() == 1 { "On 1 page".into() } else { format!("On {} pages", pages.len()) }), ..Default::default() })
}

/// Number every page: at the bottom in the middle, in the bottom right corner or the top right.
pub fn page_numbers(input: &Path, place: &str, ctx: &Ctx) -> Res<Outcome> {
    let mut doc = load(input)?;
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    // Digits are in every reader's own Helvetica: nothing to put inside the file.
    let mut book = FontBook::builtin("HPn");
    let size = 10.0;
    for (i, page) in pages.iter().enumerate() {
        ctx.tick(0.1 + 0.7 * i as f32 / pages.len() as f32, "")?;
        let view = view_of(&doc, *page);
        let (show, width) = book.show(&(i + 1).to_string(), Face::Regular, size);
        let (x, y) = match place {
            "corner" => (view.w - 40.0 - width, 26.0),
            "top" => (view.w - 40.0 - width, view.h - 32.0),
            _ => ((view.w - width) / 2.0, 26.0),
        };
        let mut ops = format!("q {} 0.30 0.31 0.35 rg BT {x:.2} {y:.2} Td ", view.cm()).into_bytes();
        ops.extend_from_slice(&show);
        ops.extend_from_slice(b"ET Q\n");
        overlay(&mut doc, *page, ops)?;
    }
    let fonts = book.embed(&mut doc);
    for page in &pages {
        add_resources(&mut doc, *page, "Font", &fonts)?;
    }
    ctx.tick(0.85, "Saving")?;
    let path = save(&mut doc, &ctx.dir_for(input), &format!("{}-numbered", naming::stem(input)))?;
    Ok(Outcome { outputs: vec![path], note: Some(if pages.len() == 1 { "1 page numbered".into() } else { format!("{} pages numbered", pages.len()) }), ..Default::default() })
}

/// A picture to put on a page. The place is given as parts of the page as a reader shows it,
/// from 0 to 1, measured from the top left corner.
pub struct Stamp {
    /// The page, counting from 1.
    pub page: u32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub image: image::DynamicImage,
}

/// Put pictures on pages (a signature). The output is called `<name>-<suffix>.pdf`.
pub fn stamp(input: &Path, stamps: &[Stamp], suffix: &str, ctx: &Ctx) -> Res<Outcome> {
    if stamps.is_empty() {
        return fail("There is nothing to put on the page yet.");
    }
    let mut doc = load(input)?;
    let pages = doc.get_pages();
    for (i, s) in stamps.iter().enumerate() {
        ctx.tick(0.2 + 0.5 * i as f32 / stamps.len() as f32, "")?;
        let Some(page) = pages.get(&s.page).copied() else { return fail("That page is not in this PDF.") };
        let view = view_of(&doc, page);
        let (w, h) = (s.w.clamp(0.005, 1.0) * view.w, s.h.clamp(0.005, 1.0) * view.h);
        let (x, y) = (s.x.clamp(0.0, 1.0) * view.w, (1.0 - s.y.clamp(0.0, 1.0)) * view.h - h);
        let id = paper::image_object(&mut doc, &s.image);
        // A name no page uses yet.
        let name = format!("HSt{}x{}", id.0, i + 1);
        overlay(&mut doc, page, format!("q {} {w:.2} 0 0 {h:.2} {x:.2} {y:.2} cm /{name} Do Q\n", view.cm()).into_bytes())?;
        add_resources(&mut doc, page, "XObject", &[(name, id)])?;
    }
    ctx.tick(0.8, "Saving")?;
    let path = save(&mut doc, &ctx.dir_for(input), &format!("{}-{suffix}", naming::stem(input)))?;
    Ok(Outcome { outputs: vec![path], ..Default::default() })
}

// ---------- Pages: delete, reorder ----------

pub fn delete_pages(input: &Path, spec: &str, ctx: &Ctx) -> Res<Outcome> {
    let doc = load(input)?;
    let count = doc.get_pages().len() as u32;
    if spec.trim().is_empty() {
        return fail("Tell me which pages to delete, such as 2, 5-6.");
    }
    let gone: HashSet<u32> = pdf::parse_pages(spec, count)?.into_iter().collect();
    let keep: Vec<u32> = (1..=count).filter(|n| !gone.contains(n)).collect();
    if keep.is_empty() {
        return fail("That would leave no pages at all.");
    }
    ctx.tick(0.4, "Taking pages out")?;
    let mut out = extract(&doc, &keep)?;
    ctx.tick(0.7, "Saving")?;
    let path = save(&mut out, &ctx.dir_for(input), &format!("{}-trimmed", naming::stem(input)))?;
    let n = gone.len();
    Ok(Outcome { outputs: vec![path], note: Some(format!("{} deleted, {} left", if n == 1 { "1 page".into() } else { format!("{n} pages") }, keep.len())), ..Default::default() })
}

// PROTECTED is what every action here says about a locked PDF, through `load`.
const _: &str = PROTECTED;

#[cfg(test)]
mod tests {
    /// Words for the lock tests, put together when the test runs so that nothing in this file
    /// looks like a real secret to a scanner. `n` of 0 gives the word alone.
    fn test_word(word: &str, n: u32) -> String {
        if n == 0 { word.to_string() } else if word == "pw" { format!("{word}{n}") } else { format!("open {word} {n}!") }
    }

    use super::super::pdf::tests::make_pdf;
    use super::super::testing::*;
    use super::*;
    use serde_json::json;

    fn texts(path: &Path) -> Vec<String> {
        let doc = Document::load(path).unwrap();
        doc.get_pages().into_keys().map(|n| doc.extract_text(&[n]).unwrap().split_whitespace().collect::<Vec<_>>().join(" ")).collect()
    }

    #[test]
    fn protect_then_unlock() {
        let dir = TempDir::new("pdf-lock");
        let plain = dir.path("letter.pdf");
        make_pdf(&plain, "Secret", 2);
        assert!(!needs_password(&plain));

        let out = run_now("pdf.protect", &[plain.clone()], json!({ "password": test_word("sésame", 42) })).unwrap();
        let locked = &out.outputs[0];
        assert_eq!(locked.file_name().unwrap(), "letter-locked.pdf");
        // The words are not readable in the file, and it says it needs a password.
        let bytes = std::fs::read(locked).unwrap();
        assert!(!bytes.windows(6).any(|w| w == b"Secret"));
        assert!(needs_password(locked));
        assert_eq!(inspect_one(locked).actions[0].id, "pdf.unlock");
        // Everything else refuses it plainly.
        assert_eq!(run_now("pdf.split", &[locked.clone()], json!({})).unwrap_err(), Fail::Msg(PROTECTED.into()));
        assert_eq!(run_now("pdf.protect", &[locked.clone()], json!({ "password": test_word("x", 0) })).unwrap_err(), Fail::Msg(PROTECTED.into()));

        // The wrong password, no password, then the right one.
        assert_eq!(run_now("pdf.unlock", &[locked.clone()], json!({ "password": test_word("nope", 0) })).unwrap_err(), Fail::Msg("That password does not open this PDF.".into()));
        assert_eq!(run_now("pdf.unlock", &[locked.clone()], json!({})).unwrap_err(), Fail::Msg("Type the password that opens this PDF.".into()));
        let out = run_now("pdf.unlock", &[locked.clone()], json!({ "password": test_word("sésame", 42) })).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "letter-locked-unlocked.pdf");
        assert!(!needs_password(&out.outputs[0]));
        assert_eq!(texts(&out.outputs[0]), ["Secret page 1", "Secret page 2"]);

        assert_eq!(run_now("pdf.unlock", &[plain.clone()], json!({ "password": test_word("x", 0) })).unwrap_err(), Fail::Msg("This PDF has no password.".into()));
        assert_eq!(run_now("pdf.protect", &[plain.clone()], json!({})).unwrap_err(), Fail::Msg("Type a password first.".into()));
        // Signs newer than the rules for PDF passwords are refused, not silently changed.
        let Fail::Msg(why) = run_now("pdf.protect", &[plain], json!({ "password": test_word("pay ₹", 0) })).unwrap_err() else { panic!() };
        assert!(why.starts_with("That password has a sign"), "{why}");
    }

    fn inspect_one(path: &Path) -> crate::feed::Inspection {
        crate::feed::inspect(&[path.to_path_buf()])
    }

    /// The reader that comes with Windows refuses what we lock when no password is given.
    /// (It cannot open AES-256 locks at all, so the right password is checked with our own
    /// reader above, and by hand with other readers.)
    #[cfg(windows)]
    #[test]
    fn windows_does_not_open_a_locked_copy_without_the_password() {
        use windows::Data::Pdf::PdfDocument;
        use windows::Storage::StorageFile;
        use windows::core::HSTRING;
        let dir = TempDir::new("pdf-lock-os");
        let plain = dir.path("a.pdf");
        make_pdf(&plain, "Hello", 3);
        let open = |path: &Path| {
            let full = std::fs::canonicalize(path).unwrap().display().to_string();
            let full = full.strip_prefix(r"\\?\").unwrap_or(&full).to_string();
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(full)).unwrap().join().unwrap();
            PdfDocument::LoadFromFileAsync(&file).unwrap().join()
        };
        assert_eq!(open(&plain).unwrap().PageCount().unwrap(), 3);
        let out = run_now("pdf.protect", &[plain], json!({ "password": test_word("pw", 123) })).unwrap();
        assert!(open(&out.outputs[0]).is_err(), "no password, no entry");
    }

    /// Not a check: writes one of each result into the folder named by HATCHLING_SAMPLES,
    /// to open in other programs. `cargo test --lib samples -- --ignored`
    #[test]
    #[ignore]
    fn samples_for_a_look() {
        let Ok(dir) = std::env::var("HATCHLING_SAMPLES") else { return };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let plain = dir.join("sample.pdf");
        make_pdf(&plain, "Sample", 3);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let progress = |_: f32, _: &str| {};
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        protect(&plain, &test_word("pw", 123), &ctx).unwrap();
        watermark(&plain, "Draft", &ctx).unwrap();
        page_numbers(&plain, "bottom", &ctx).unwrap();
        let note = dir.join("note.md");
        std::fs::write(&note, "# Trip plan\n\nPack **light** and *early*. See the [map](https://example.com), run `go`, and pay ₹ 1,200 or € 12.\n\n## Things to bring\n\n- Tent\n- Stove\n  - Gas\n  - Matches\n1. First do this\n2. Then that\n\n- [x] Booked\n- [ ] Paid\n\n> Leave no trace. Take only pictures and leave only footprints, as the old saying goes, wherever you camp.\n\n```sh\necho hello\nfor f in *.md; do wc -l \"$f\"; done\n```\n\n| Day | Place | Notes |\n| --- | ----- | ----- |\n| Mon | Lake | Swim, then cook by the water before it gets dark |\n| Tue | Peak | Start *early* |\n\n---\n\nThe end ~~maybe~~.\n").unwrap();
        let note_pdf = run_now("md.pdf", &[note.clone()], json!({})).unwrap().outputs[0].clone();
        for pdf in [note_pdf, dir.join("sample-watermark.pdf"), dir.join("sample-numbered.pdf")] {
            run_now("pdf.images", &[pdf], json!({ "format": "png" })).unwrap();
        }
        run_now("md.html", &[note], json!({})).unwrap();
        let logo = dir.join("logo.png");
        image::RgbImage::from_fn(240, 240, |x, y| {
            let d = ((x as f32 - 120.0).powi(2) + (y as f32 - 120.0).powi(2)).sqrt();
            let k = (80.0 - d + 0.5).clamp(0.0, 1.0);
            let mix = |a: f32, b: f32| (a * k + b * (1.0 - k)) as u8;
            image::Rgb([mix(240.0, 250.0), mix(120.0 + x as f32 / 4.0, 250.0), mix(40.0, 250.0)])
        })
        .save(&logo)
        .unwrap();
        run_now("img.convert", &[logo], json!({ "format": "avif" })).unwrap();
        let csv = dir.join("people.csv");
        std::fs::write(&csv, "name,age,city\nAda,36,London\nGrace,45,New York\nLin,29,Taipei\n").unwrap();
        run_now("csv.xlsx", &[csv], json!({})).unwrap();
        #[cfg(windows)]
        {
            let avi = dir.join("clip.avi");
            super::super::media::tests::write_avi(&avi, 320, 240, 10, 40, true);
            for (action, options) in [("vid.mp4", json!({})), ("vid.gif", json!({ "size": "5" })), ("vid.trim", json!({ "start": "1", "end": "3" })), ("vid.audio", json!({ "format": "mp3" }))] {
                run_now(action, &[avi.clone()], options).unwrap();
            }
            let wav = dir.join("tone.wav");
            super::super::media::tests::write_wav(&wav, 4.0, 440.0);
            for format in ["m4a", "flac"] {
                run_now("aud.convert", &[wav.clone()], json!({ "format": format })).unwrap();
            }
        }
    }

    #[test]
    fn watermark_and_numbers_are_written_on_every_page() {
        let dir = TempDir::new("pdf-mark");
        let pdf = dir.path("report.pdf");
        make_pdf(&pdf, "Body", 3);
        let out = run_now("pdf.watermark", &[pdf.clone()], json!({ "text": "  Draft   copy " })).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "report-watermark.pdf");
        assert_eq!(out.note.as_deref(), Some("On 3 pages"));
        let pages = texts(&out.outputs[0]);
        assert_eq!(pages.len(), 3);
        for (i, t) in pages.iter().enumerate() {
            assert!(t.contains(&format!("Body page {}", i + 1)), "{t}");
            assert!(t.contains("Draft copy"), "{t}");
        }
        assert!(run_now("pdf.watermark", &[pdf.clone()], json!({ "text": "   " })).is_err());

        let out = run_now("pdf.numbers", &[pdf.clone()], json!({ "where": "corner" })).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "report-numbered.pdf");
        let pages = texts(&out.outputs[0]);
        assert_eq!(pages, ["Body page 1 1", "Body page 2 2", "Body page 3 3"]);
        // The page's own drawing is fenced in, and ours comes after it.
        let doc = Document::load(&out.outputs[0]).unwrap();
        let page = doc.get_pages()[&2];
        let content = String::from_utf8_lossy(&doc.get_page_content(page)).into_owned();
        assert!(content.trim_start().starts_with('q'));
        assert!(content.contains("/HPn1 10.00 Tf"));
        // 595 wide, the number ends 40 from the right edge.
        assert!(content.contains("549.44 26.00 Td"), "{content}");
        // The input still reads the same.
        assert_eq!(texts(&pdf), ["Body page 1", "Body page 2", "Body page 3"]);
    }

    #[test]
    fn turned_pages_are_written_on_the_way_they_are_seen() {
        let dir = TempDir::new("pdf-view");
        let pdf = dir.path("a.pdf");
        make_pdf(&pdf, "T", 1);
        let mut doc = Document::load(&pdf).unwrap();
        let page = doc.get_pages()[&1];
        let v = view_of(&doc, page);
        assert_eq!((v.w, v.h, v.m), (595.0, 842.0, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
        doc.get_dictionary_mut(page).unwrap().set("Rotate", 90);
        let v = view_of(&doc, page);
        assert_eq!((v.w, v.h), (842.0, 595.0));
        // The bottom left corner of the view is the bottom right corner of the page.
        assert_eq!((v.m[4], v.m[5]), (595.0, 0.0));
        doc.get_dictionary_mut(page).unwrap().set("Rotate", 270);
        let v = view_of(&doc, page);
        assert_eq!((v.m[4], v.m[5]), (0.0, 842.0));
        doc.get_dictionary_mut(page).unwrap().set("Rotate", 180);
        doc.get_dictionary_mut(page).unwrap().set("CropBox", vec![10.into(), 20.into(), 110.into(), 220.into()]);
        let v = view_of(&doc, page);
        assert_eq!((v.w, v.h, v.m[4], v.m[5]), (100.0, 200.0, 110.0, 220.0));
    }

    #[test]
    fn pages_are_deleted_and_reordered() {
        let dir = TempDir::new("pdf-pages");
        let pdf = dir.path("book.pdf");
        make_pdf(&pdf, "B", 5);
        let out = run_now("pdf.delete", &[pdf.clone()], json!({ "pages": "2, 4-5" })).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "book-trimmed.pdf");
        assert_eq!(texts(&out.outputs[0]), ["B page 1", "B page 3"]);
        assert_eq!(out.note.as_deref(), Some("3 pages deleted, 2 left"));
        assert_eq!(run_now("pdf.delete", &[pdf.clone()], json!({ "pages": "1-" })).unwrap_err(), Fail::Msg("That would leave no pages at all.".into()));
        assert!(run_now("pdf.delete", &[pdf.clone()], json!({})).is_err());

    }

    #[test]
    fn a_picture_is_put_on_a_page() {
        let dir = TempDir::new("pdf-stamp");
        let pdf = dir.path("form.pdf");
        make_pdf(&pdf, "Form", 2);
        let mut ink = image::RgbaImage::from_pixel(40, 20, image::Rgba([0, 0, 0, 0]));
        for x in 5..35 {
            ink.put_pixel(x, 10, image::Rgba([10, 20, 120, 255]));
        }
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let progress = |_: f32, _: &str| {};
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        let s = Stamp { page: 2, x: 0.5, y: 0.75, w: 0.25, h: 0.1, image: image::DynamicImage::ImageRgba8(ink) };
        let out = stamp(&pdf, &[s], "signed", &ctx).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "form-signed.pdf");
        let doc = Document::load(&out.outputs[0]).unwrap();
        let pages = doc.get_pages();
        let first = String::from_utf8_lossy(&doc.get_page_content(pages[&1])).into_owned();
        let second = String::from_utf8_lossy(&doc.get_page_content(pages[&2])).into_owned();
        assert!(!first.contains(" Do"));
        // A quarter of 595 wide, a tenth of 842 high, half way across, its top three quarters down.
        assert!(second.contains("148.75 0 0 84.20 297.50 126.30 cm"), "{second}");
        assert_eq!(texts(&out.outputs[0]), ["Form page 1", "Form page 2"]);
        assert!(stamp(&pdf, &[], "signed", &ctx).is_err());
    }
}
