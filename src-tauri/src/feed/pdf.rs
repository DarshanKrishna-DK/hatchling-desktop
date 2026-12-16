//! PDF chores with `lopdf`: merge, split, pick pages, rotate, shrink, pictures to PDF and
//! reading the text. Nothing here draws a page; turning pages into pictures is in `native`.

use super::naming::{self, Pending};
use super::{Ctx, Fail, Outcome, Res, check_size, fail, images};
use lopdf::{Dictionary, Document, Object, ObjectId, SaveOptions, Stream, dictionary};
use std::collections::{BTreeMap, HashSet};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

const PROTECTED: &str = "This PDF is password protected.";
const BROKEN: &str = "I could not read this PDF. It may be damaged.";

fn pdf_fail(e: lopdf::Error) -> Fail {
    match e {
        lopdf::Error::InvalidPassword | lopdf::Error::Decryption(_) => Fail::Msg(PROTECTED.into()),
        lopdf::Error::IO(io) => io.into(),
        _ => Fail::Msg(BROKEN.into()),
    }
}

/// Page count without reading the whole file. `None` when it cannot be told quickly.
pub fn page_count(path: &Path) -> Option<u32> {
    Document::load_metadata(path).ok().map(|m| m.page_count).filter(|n| *n > 0)
}

fn load(path: &Path) -> Res<Document> {
    check_size(path)?;
    let mut doc = Document::load(path).map_err(pdf_fail)?;
    if doc.is_encrypted() {
        if !doc.was_encrypted() {
            return fail(PROTECTED);
        }
        // It opened without a password (only an owner lock): save the result unlocked.
        if let Ok(id) = doc.trailer.get(b"Encrypt").and_then(Object::as_reference) {
            doc.objects.remove(&id);
        }
        doc.trailer.remove(b"Encrypt");
        doc.encryption_state = None;
    }
    if doc.get_pages().is_empty() {
        return fail("This PDF has no pages.");
    }
    Ok(doc)
}

/// Write `doc` as `stem.pdf` in `dir`. Uses object streams, which keeps the file small.
fn save(doc: &mut Document, dir: &Path, stem: &str) -> Res<PathBuf> {
    if doc.version.as_str() < "1.5" {
        doc.version = "1.5".into();
    }
    let pending = Pending::file(dir, stem, "pdf")?;
    {
        let file = std::fs::File::create(pending.path())?;
        let mut w = BufWriter::new(file);
        let options = SaveOptions::builder().use_object_streams(true).use_xref_streams(true).build();
        doc.save_with_options(&mut w, options)?;
        std::io::Write::flush(&mut w)?;
    }
    pending.commit()
}

// ---------- Page tree helpers ----------

/// A page attribute that may be set on the page or on any of its parents.
fn inherited(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut current = page_id;
    let mut seen = HashSet::new();
    while seen.insert(current) {
        let node = doc.get_dictionary(current).ok()?;
        if let Ok(value) = node.get(key) {
            if !matches!(doc.dereference(value), Ok((_, Object::Null)) | Err(_)) {
                return Some(value.clone());
            }
        }
        current = node.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

/// The page with everything it inherits written on it, so it can leave its tree.
fn standalone_page(doc: &Document, page_id: ObjectId) -> Res<Dictionary> {
    let mut page = doc.get_dictionary(page_id).map_err(pdf_fail)?.clone();
    for key in [&b"MediaBox"[..], b"CropBox", b"Resources", b"Rotate"] {
        if let Some(v) = inherited(doc, page_id, key) {
            page.set(key, v);
        }
    }
    if !page.has(b"MediaBox") {
        // Letter size is what readers assume when a page has no size at all.
        page.set("MediaBox", vec![0.into(), 0.into(), 612.into(), 792.into()]);
    }
    Ok(page)
}

fn push_refs(obj: &Object, out: &mut Vec<ObjectId>) {
    match obj {
        Object::Reference(id) => out.push(*id),
        Object::Array(a) => a.iter().for_each(|o| push_refs(o, out)),
        Object::Dictionary(d) => d.iter().for_each(|(_, o)| push_refs(o, out)),
        Object::Stream(s) => s.dict.iter().for_each(|(_, o)| push_refs(o, out)),
        _ => {}
    }
}

/// Replace references to objects that are not in the document with null.
fn null_dangling(obj: &mut Object, known: &HashSet<ObjectId>) {
    match obj {
        Object::Reference(id) if !known.contains(id) => *obj = Object::Null,
        Object::Array(a) => a.iter_mut().for_each(|o| null_dangling(o, known)),
        Object::Dictionary(d) => d.iter_mut().for_each(|(_, o)| null_dangling(o, known)),
        Object::Stream(s) => s.dict.iter_mut().for_each(|(_, o)| null_dangling(o, known)),
        _ => {}
    }
}

/// Copy the pages `page_ids` of `src`, and everything they use, into `out` under new object
/// ids starting at `out.max_id + 1`. Returns the new page ids in order. The pages point at
/// `parent`. Links to pages that are not copied become dead links.
fn copy_pages(src: &Document, page_ids: &[ObjectId], out: &mut Document, parent: ObjectId) -> Res<Vec<ObjectId>> {
    let all_pages: HashSet<ObjectId> = src.get_pages().into_values().collect();
    let wanted: HashSet<ObjectId> = page_ids.iter().copied().collect();
    let mut picked: BTreeMap<ObjectId, Object> = BTreeMap::new();
    let mut stack = Vec::new();

    for &pid in page_ids {
        if picked.contains_key(&pid) {
            continue;
        }
        let mut page = standalone_page(src, pid)?;
        page.remove(b"Parent");
        let obj = Object::Dictionary(page);
        push_refs(&obj, &mut stack);
        picked.insert(pid, obj);
    }
    while let Some(id) = stack.pop() {
        if picked.contains_key(&id) || (all_pages.contains(&id) && !wanted.contains(&id)) {
            continue;
        }
        let Ok(obj) = src.get_object(id) else { continue };
        if obj.as_dict().map(|d| d.has_type(b"Pages")).unwrap_or(false) {
            continue;
        }
        push_refs(obj, &mut stack);
        picked.insert(id, obj.clone());
    }

    // New ids, then rewrite the references.
    let mut map: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
    for old in picked.keys() {
        out.max_id += 1;
        map.insert(*old, (out.max_id, 0));
    }
    fn remap(obj: &mut Object, map: &BTreeMap<ObjectId, ObjectId>) {
        match obj {
            Object::Reference(id) => match map.get(id) {
                Some(new) => *id = *new,
                None => *obj = Object::Null,
            },
            Object::Array(a) => a.iter_mut().for_each(|o| remap(o, map)),
            Object::Dictionary(d) => d.iter_mut().for_each(|(_, o)| remap(o, map)),
            Object::Stream(s) => s.dict.iter_mut().for_each(|(_, o)| remap(o, map)),
            _ => {}
        }
    }
    for (old, mut obj) in picked {
        remap(&mut obj, &map);
        if wanted.contains(&old) {
            if let Object::Dictionary(d) = &mut obj {
                d.set("Parent", parent);
            }
        }
        out.objects.insert(map[&old], obj);
    }
    Ok(page_ids.iter().map(|id| map[id]).collect())
}

/// An empty document with a page tree root. Returns the document and the root's id.
fn new_document(version: &str) -> (Document, ObjectId) {
    let mut doc = Document::with_version(if version < "1.5" { "1.5" } else { version });
    let pages_id = doc.new_object_id();
    (doc, pages_id)
}

/// Write the page tree root and the catalog once all pages are in.
fn finish_document(doc: &mut Document, pages_id: ObjectId, kids: &[ObjectId]) {
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids.iter().map(|id| Object::Reference(*id)).collect::<Vec<_>>(),
            "Count" => kids.len() as i64,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
}

/// A new document holding the given pages (1-based numbers) of `src`, in that order.
fn extract(src: &Document, numbers: &[u32]) -> Res<Document> {
    let pages = src.get_pages();
    let ids: Vec<ObjectId> = numbers.iter().filter_map(|n| pages.get(n).copied()).collect();
    if ids.is_empty() {
        return fail("None of those pages are in this PDF.");
    }
    let (mut out, pages_id) = new_document(&src.version);
    let kids = copy_pages(src, &ids, &mut out, pages_id)?;
    finish_document(&mut out, pages_id, &kids);
    Ok(out)
}

// ---------- Merge ----------

/// "File 2" sorts before "File 10".
fn natural_key(name: &str) -> Vec<(u8, u64, String)> {
    let mut out = Vec::new();
    let mut chars = name.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() {
            let mut n = 0u64;
            while let Some(d) = chars.peek().and_then(|c| c.to_digit(10)) {
                n = n.saturating_mul(10).saturating_add(d as u64);
                chars.next();
            }
            out.push((0, n, String::new()));
        } else {
            let mut s = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_ascii_digit() {
                    break;
                }
                s.extend(c.to_lowercase());
                chars.next();
            }
            out.push((1, 0, s));
        }
    }
    out
}

pub fn merge(inputs: &[PathBuf], order: &str, shrink_level: Option<&str>, ctx: &Ctx) -> Res<Outcome> {
    if inputs.len() < 2 {
        return fail("Merging needs two PDFs or more.");
    }
    let mut ordered: Vec<&PathBuf> = inputs.iter().collect();
    if order != "fed" {
        ordered.sort_by_key(|p| natural_key(&super::file_name(p)));
    }
    let (mut out, pages_id) = new_document("1.5");
    let mut kids = Vec::new();
    let mut before = 0u64;
    let work = if shrink_level.is_some() { 0.5 } else { 0.85 };
    for (i, path) in ordered.iter().enumerate() {
        ctx.tick(work * i as f32 / ordered.len() as f32, &format!("Reading {} of {}", i + 1, ordered.len()))?;
        before += std::fs::metadata(path)?.len();
        let doc = load(path)?;
        let ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
        kids.extend(copy_pages(&doc, &ids, &mut out, pages_id)?);
    }
    finish_document(&mut out, pages_id, &kids);
    if let Some(level) = shrink_level {
        shrink_images(&mut out, level, ctx, 0.5, 0.9)?;
        out.compress();
    }
    ctx.tick(0.92, "Saving")?;
    let first = ordered[0];
    let path = save(&mut out, &ctx.dir_for(first), &format!("{}-merged", naming::stem(first)))?;
    let after = std::fs::metadata(&path)?.len();
    Ok(Outcome {
        outputs: vec![path],
        saved: shrink_level.map(|_| (before, after)),
        note: Some(format!("{} pages from {} PDFs", kids.len(), ordered.len())),
        ..Default::default()
    })
}

// ---------- Split and pick ----------

pub fn split(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    let doc = load(input)?;
    let n = doc.get_pages().len() as u32;
    if n < 2 {
        return fail("This PDF has only one page.");
    }
    let stem = naming::stem(input);
    let folder = Pending::dir(&ctx.dir_for(input), &format!("{stem}-pages"))?;
    let width = n.to_string().len().max(2);
    for page in 1..=n {
        ctx.tick((page - 1) as f32 / n as f32, &format!("Page {page} of {n}"))?;
        let mut one = extract(&doc, &[page])?;
        let name = format!("{stem}-{page:0width$}.pdf");
        let file = std::fs::File::create(folder.path().join(name))?;
        let mut w = BufWriter::new(file);
        one.save_with_options(&mut w, SaveOptions::builder().use_object_streams(true).use_xref_streams(true).build())?;
        std::io::Write::flush(&mut w)?;
    }
    ctx.check()?;
    Ok(Outcome { outputs: vec![folder.commit()?], note: Some(format!("{n} pages, one PDF each")), ..Default::default() })
}

/// Read "1-3, 7, 10-" into page numbers, in the order of the document, each once.
pub fn parse_pages(spec: &str, count: u32) -> Res<Vec<u32>> {
    const HELP: &str = "I could not read that page list. Try something like 1-3, 7.";
    let mut picked = std::collections::BTreeSet::new();
    let mut any = false;
    for part in spec.split([',', ';', ' ']).map(str::trim).filter(|p| !p.is_empty()) {
        any = true;
        let (a, b) = match part.split_once(['-', '–']) {
            Some((a, b)) => (a.trim(), b.trim()),
            None => (part, part),
        };
        let from: u32 = if a.is_empty() { 1 } else { a.parse().map_err(|_| Fail::Msg(HELP.into()))? };
        let to: u32 = if b.is_empty() { count } else { b.parse().map_err(|_| Fail::Msg(HELP.into()))? };
        if from == 0 || to == 0 || from > to {
            return fail(HELP);
        }
        if from > count {
            return fail(if count == 1 { "This PDF has only 1 page.".to_string() } else { format!("This PDF has only {count} pages.") });
        }
        picked.extend(from..=to.min(count));
    }
    if !any {
        return fail("Tell me which pages to keep, such as 1-3, 7.");
    }
    Ok(picked.into_iter().collect())
}

pub fn pick(input: &Path, spec: &str, ctx: &Ctx) -> Res<Outcome> {
    let doc = load(input)?;
    let count = doc.get_pages().len() as u32;
    let numbers = parse_pages(spec, count)?;
    ctx.tick(0.4, "Picking pages")?;
    let mut out = extract(&doc, &numbers)?;
    ctx.tick(0.7, "Saving")?;
    let path = save(&mut out, &ctx.dir_for(input), &format!("{}-picked", naming::stem(input)))?;
    let n = numbers.len();
    Ok(Outcome {
        outputs: vec![path],
        note: Some(if n == 1 { format!("1 page of {count}") } else { format!("{n} pages of {count}") }),
        ..Default::default()
    })
}

// ---------- Rotate ----------

pub fn rotate(input: &Path, turn: &str, ctx: &Ctx) -> Res<Outcome> {
    let angle: i64 = match turn {
        "90" => 90,
        "180" => 180,
        "270" => 270,
        _ => return fail("I can turn pages right, left or upside down."),
    };
    let mut doc = load(input)?;
    ctx.tick(0.3, "Turning pages")?;
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    for id in &pages {
        let current = inherited(&doc, *id, b"Rotate").and_then(|o| doc.dereference(&o).ok().and_then(|(_, o)| o.as_i64().ok())).unwrap_or(0);
        let page = doc.get_dictionary_mut(*id).map_err(pdf_fail)?;
        page.set("Rotate", (current + angle).rem_euclid(360));
    }
    ctx.tick(0.6, "Saving")?;
    let path = save(&mut doc, &ctx.dir_for(input), &format!("{}-rotated", naming::stem(input)))?;
    Ok(Outcome { outputs: vec![path], note: Some(if pages.len() == 1 { "1 page turned".into() } else { format!("{} pages turned", pages.len()) }), ..Default::default() })
}

// ---------- Shrink ----------

struct Level {
    /// Pictures with a longer side than this are scaled down to it.
    max_side: u32,
    quality: u8,
    /// Also turn pictures that are stored without loss into JPEG.
    lossless_to_jpeg: bool,
}

fn level_of(name: &str) -> Level {
    match name {
        "light" => Level { max_side: 2400, quality: 84, lossless_to_jpeg: false },
        "small" => Level { max_side: 1100, quality: 58, lossless_to_jpeg: true },
        _ => Level { max_side: 1600, quality: 72, lossless_to_jpeg: true },
    }
}

/// How many colour channels a colour space has, for the simple ones we can re-encode.
fn channels(doc: &Document, cs: &Object) -> Option<u8> {
    let (_, cs) = doc.dereference(cs).ok()?;
    match cs {
        Object::Name(n) => match n.as_slice() {
            b"DeviceRGB" | b"CalRGB" => Some(3),
            b"DeviceGray" | b"CalGray" => Some(1),
            _ => None,
        },
        Object::Array(a) => {
            let name = a.first()?.as_name().ok()?;
            match name {
                b"ICCBased" => {
                    let (_, profile) = doc.dereference(a.get(1)?).ok()?;
                    match profile.as_stream().ok()?.dict.get(b"N").ok()?.as_i64().ok()? {
                        3 => Some(3),
                        1 => Some(1),
                        _ => None,
                    }
                }
                b"CalRGB" => Some(3),
                b"CalGray" => Some(1),
                _ => None,
            }
        }
        _ => None,
    }
}

/// A smaller version of one picture inside a PDF, or `None` to leave it as it is.
fn smaller_image(doc: &Document, stream: &Stream, level: &Level) -> Option<(Vec<u8>, u32, u32, u8)> {
    let d = &stream.dict;
    if d.get(b"Subtype").and_then(Object::as_name).ok()? != b"Image" {
        return None;
    }
    let flag = |k: &[u8]| d.get(k).and_then(Object::as_bool).unwrap_or(false);
    if flag(b"ImageMask") || d.has(b"Mask") || d.has(b"Decode") {
        return None;
    }
    let int = |k: &[u8]| d.get(k).ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_i64().ok());
    let (w, h) = (int(b"Width")? as u32, int(b"Height")? as u32);
    if w < 64 || h < 64 || int(b"BitsPerComponent")? != 8 {
        return None;
    }
    let ch = channels(doc, d.get(b"ColorSpace").ok()?)?;
    let filters = stream.filters().unwrap_or_default();
    let img = match filters.as_slice() {
        [b"DCTDecode"] => {
            let img = image::load_from_memory_with_format(&stream.content, image::ImageFormat::Jpeg).ok()?;
            match (ch, img.color()) {
                (3, image::ColorType::Rgb8) | (1, image::ColorType::L8) => img,
                _ => return None,
            }
        }
        [] | [b"FlateDecode"] | [b"LZWDecode"] if level.lossless_to_jpeg && w.max(h) >= 256 => {
            let raw = stream.decompressed_content_with_limit(512 * 1024 * 1024).ok()?;
            let need = w as usize * h as usize * ch as usize;
            if raw.len() < need {
                return None;
            }
            let raw = raw[..need].to_vec();
            if ch == 3 {
                image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(w, h, raw)?)
            } else {
                image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, raw)?)
            }
        }
        _ => return None,
    };
    let long = w.max(h);
    let img = if long > level.max_side {
        let s = level.max_side as f64 / long as f64;
        images::resize_to(&img, ((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1))?
    } else {
        img
    };
    let jpeg = images::encode_jpeg(&img, level.quality).ok()?;
    // Only worth it when it clearly saves space.
    if jpeg.len() as f64 > stream.content.len() as f64 * 0.9 {
        return None;
    }
    Some((jpeg, img.width(), img.height(), ch))
}

/// Recompress the pictures in `doc`. Progress runs from `from` to `to`.
fn shrink_images(doc: &mut Document, level: &str, ctx: &Ctx, from: f32, to: f32) -> Res<usize> {
    let level = level_of(level);
    let ids: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|(_, o)| o.as_stream().map(|s| s.dict.get(b"Subtype").and_then(Object::as_name).map(|n| n == b"Image").unwrap_or(false)).unwrap_or(false))
        .map(|(id, _)| *id)
        .collect();
    let mut changed = 0;
    for (i, id) in ids.iter().enumerate() {
        ctx.tick(from + (to - from) * i as f32 / ids.len().max(1) as f32, &format!("Picture {} of {}", i + 1, ids.len()))?;
        let Some((jpeg, w, h, ch)) = doc.objects.get(id).and_then(|o| o.as_stream().ok()).and_then(|s| smaller_image(doc, s, &level)) else {
            continue;
        };
        if let Some(Object::Stream(s)) = doc.objects.get_mut(id) {
            let was_jpeg = s.filters().map(|f| f == [b"DCTDecode"]).unwrap_or(false);
            s.dict.set("Width", w as i64);
            s.dict.set("Height", h as i64);
            s.dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
            s.dict.remove(b"DecodeParms");
            if !was_jpeg && !matches!(s.dict.get(b"ColorSpace"), Ok(Object::Array(_)) | Ok(Object::Reference(_))) {
                s.dict.set("ColorSpace", Object::Name(if ch == 3 { b"DeviceRGB".to_vec() } else { b"DeviceGray".to_vec() }));
            }
            s.set_content(jpeg);
            changed += 1;
        }
    }
    Ok(changed)
}

pub fn shrink(input: &Path, level: &str, ctx: &Ctx) -> Res<Outcome> {
    let before = std::fs::metadata(input)?.len();
    let mut doc = load(input)?;
    shrink_images(&mut doc, level, ctx, 0.05, 0.8)?;
    ctx.tick(0.82, "Tidying up")?;
    doc.prune_objects();
    doc.compress();
    ctx.tick(0.9, "Saving")?;
    // Write to a scratch file first: if it is not smaller, nothing is kept.
    let dir = ctx.dir_for(input);
    let pending = Pending::file(&dir, &format!("{}-small", naming::stem(input)), "pdf")?;
    {
        if doc.version.as_str() < "1.5" {
            doc.version = "1.5".into();
        }
        let file = std::fs::File::create(pending.path())?;
        let mut w = BufWriter::new(file);
        doc.save_with_options(&mut w, SaveOptions::builder().use_object_streams(true).use_xref_streams(true).build())?;
        std::io::Write::flush(&mut w)?;
    }
    let after = std::fs::metadata(pending.path())?.len();
    if after as f64 > before as f64 * 0.97 {
        return fail("This PDF is already as small as I can make it.");
    }
    Ok(Outcome { outputs: vec![pending.commit()?], saved: Some((before, after)), ..Default::default() })
}

// ---------- Pictures to PDF ----------

/// A4 in points. Each page takes the shape of its picture, with this as the longer side.
const PAGE_LONG: f32 = 842.0;

pub fn from_images(inputs: &[PathBuf], ctx: &Ctx) -> Res<Outcome> {
    let (mut doc, pages_id) = new_document("1.5");
    let mut kids = Vec::new();
    let mut ordered: Vec<&PathBuf> = inputs.iter().collect();
    ordered.sort_by_key(|p| natural_key(&super::file_name(p)));
    for (i, path) in ordered.iter().enumerate() {
        ctx.tick(0.9 * i as f32 / ordered.len() as f32, &format!("Picture {} of {}", i + 1, ordered.len()))?;
        check_size(path)?;
        let (stream, w, h) = image_xobject(path)?;
        let image_id = doc.add_object(stream);
        let scale = PAGE_LONG / w.max(h) as f32;
        let (pw, ph) = (w as f32 * scale, h as f32 * scale);
        let content = format!("q {pw:.2} 0 0 {ph:.2} 0 0 cm /Im0 Do Q");
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), Object::Real(pw as f64), Object::Real(ph as f64)],
            "Contents" => content_id,
            "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => image_id } },
        });
        kids.push(page_id);
    }
    finish_document(&mut doc, pages_id, &kids);
    ctx.tick(0.92, "Saving")?;
    let first = ordered[0];
    let path = save(&mut doc, &ctx.dir_for(first), &naming::stem(first))?;
    Ok(Outcome { outputs: vec![path], note: Some(if kids.len() == 1 { "1 page".into() } else { format!("{} pages", kids.len()) }), ..Default::default() })
}

/// The picture as a PDF image object. JPEGs go in as they are; other kinds are stored
/// without loss.
fn image_xobject(path: &Path) -> Res<(Stream, u32, u32)> {
    let bytes = std::fs::read(path)?;
    let is_jpeg = bytes.starts_with(&[0xFF, 0xD8, 0xFF]);
    if is_jpeg && super::meta::jpeg_orientation(&bytes).unwrap_or(1) == 1 {
        if let Some((w, h, ch)) = images::jpeg_info(&bytes) {
            if ch == 1 || ch == 3 {
                let dict = dictionary! {
                    "Type" => "XObject", "Subtype" => "Image", "Width" => w as i64, "Height" => h as i64,
                    "ColorSpace" => if ch == 3 { "DeviceRGB" } else { "DeviceGray" },
                    "BitsPerComponent" => 8, "Filter" => "DCTDecode",
                };
                return Ok((Stream::new(dict, bytes).with_compression(false), w, h));
            }
        }
    }
    let img = images::load(path)?;
    let (w, h) = (img.width(), img.height());
    if is_jpeg {
        // A turned photo: bake the turn in.
        let jpeg = images::encode_jpeg(&img, 90)?;
        let gray = img.color() == image::ColorType::L8;
        let dict = dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => w as i64, "Height" => h as i64,
            "ColorSpace" => if gray { "DeviceGray" } else { "DeviceRGB" },
            "BitsPerComponent" => 8, "Filter" => "DCTDecode",
        };
        return Ok((Stream::new(dict, jpeg).with_compression(false), w, h));
    }
    let (raw, gray) = images::flat_pixels(&img);
    let dict = dictionary! {
        "Type" => "XObject", "Subtype" => "Image", "Width" => w as i64, "Height" => h as i64,
        "ColorSpace" => if gray { "DeviceGray" } else { "DeviceRGB" },
        "BitsPerComponent" => 8,
    };
    let mut stream = Stream::new(dict, raw);
    let _ = stream.compress();
    Ok((stream, w, h))
}

// ---------- Text ----------

/// The words in the PDF, page by page. Empty when the pages are scans.
pub fn text_of(doc: &Document, ctx: &Ctx) -> Res<String> {
    let numbers: Vec<u32> = doc.get_pages().into_keys().collect();
    let mut out = String::new();
    for (i, n) in numbers.iter().enumerate() {
        ctx.tick(0.1 + 0.8 * i as f32 / numbers.len() as f32, &format!("Page {} of {}", i + 1, numbers.len()))?;
        if let Ok(text) = doc.extract_text(&[*n]) {
            let text = text.trim();
            if !text.is_empty() {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(text);
            }
        }
    }
    Ok(out)
}

pub fn copy_text(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    let doc = load(input)?;
    let pages = doc.get_pages().len();
    let text = text_of(&doc, ctx)?;
    // Scans have no text inside (or only a few stray marks): read the pictures of the pages.
    let letters = text.chars().filter(|c| c.is_alphanumeric()).count();
    let text = if letters < 12 * pages.min(3) {
        drop(doc);
        match super::native::pdf_ocr(input, ctx) {
            Ok(t) if !t.trim().is_empty() => t,
            Ok(_) => return fail("I could not find any words in this PDF."),
            Err(Fail::Cancelled) => return Err(Fail::Cancelled),
            Err(e) if letters == 0 => return Err(e),
            Err(_) => text,
        }
    } else {
        text
    };
    let words = text.split_whitespace().count();
    Ok(Outcome { note: Some(if words == 1 { "1 word copied".into() } else { format!("{words} words copied") }), text: Some(text), ..Default::default() })
}

#[cfg(test)]
pub mod tests {
    use super::super::testing::*;
    use super::*;
    use lopdf::content::{Content, Operation};
    use serde_json::json;

    /// A PDF with one line of text on each page: "<tag> page <n>".
    pub fn make_pdf(path: &Path, tag: &str, pages: u32) {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        // Resources and the page size sit on the tree root, so pages inherit them.
        let mut kids = Vec::new();
        for n in 1..=pages {
            let content = Content {
                operations: vec![
                    Operation::new("BT", vec![]),
                    Operation::new("Tf", vec!["F1".into(), 24.into()]),
                    Operation::new("Td", vec![72.into(), 700.into()]),
                    Operation::new("Tj", vec![Object::string_literal(format!("{tag} page {n}"))]),
                    Operation::new("ET", vec![]),
                ],
            };
            let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
            kids.push(doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "Contents" => content_id }));
        }
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => kids.iter().map(|id| Object::Reference(*id)).collect::<Vec<_>>(),
                "Count" => pages as i64,
                "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
                "Resources" => dictionary! { "Font" => dictionary! { "F1" => font_id } },
            }),
        );
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);
        doc.save(path).unwrap();
    }

    fn texts(path: &Path) -> Vec<String> {
        let doc = Document::load(path).unwrap();
        doc.get_pages().into_keys().map(|n| doc.extract_text(&[n]).unwrap().trim().to_string()).collect()
    }

    /// A noisy picture, so that JPEG quality really changes its size.
    pub fn noisy(w: u32, h: u32) -> image::RgbImage {
        let mut seed = 12345u32;
        image::RgbImage::from_fn(w, h, |x, y| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = (seed >> 24) as u8 / 4;
            image::Rgb([(x % 256) as u8 / 2 + n, (y % 256) as u8 / 2 + n, ((x + y) % 256) as u8 / 2 + n])
        })
    }

    #[test]
    fn merge_keeps_every_page_in_order() {
        let dir = TempDir::new("pdf-merge");
        let (a, b, c) = (dir.path("part 2.pdf"), dir.path("part 10.pdf"), dir.path("part 1.pdf"));
        make_pdf(&a, "two", 2);
        make_pdf(&b, "ten", 3);
        make_pdf(&c, "one", 1);
        let before = std::fs::read(&a).unwrap();
        let out = run_now("pdf.merge", &[a.clone(), b.clone(), c.clone()], json!({})).unwrap();
        assert_eq!(out.outputs.len(), 1);
        assert_eq!(out.outputs[0].file_name().unwrap(), "part 1-merged.pdf");
        // By name, with numbers in counting order: 1, 2, 10.
        assert_eq!(texts(&out.outputs[0]), ["one page 1", "two page 1", "two page 2", "ten page 1", "ten page 2", "ten page 3"]);
        assert_eq!(std::fs::read(&a).unwrap(), before, "inputs are never changed");

        let fed = run_now("pdf.merge", &[a, b, c], json!({ "order": "fed" })).unwrap();
        assert_eq!(fed.outputs[0].file_name().unwrap(), "part 2-merged.pdf");
        assert_eq!(texts(&fed.outputs[0])[0], "two page 1");
        assert_eq!(page_count(&fed.outputs[0]), Some(6));
    }

    #[test]
    fn split_makes_one_pdf_per_page() {
        let dir = TempDir::new("pdf-split");
        let a = dir.path("book.pdf");
        make_pdf(&a, "book", 3);
        let out = run_now("pdf.split", &[a], json!({})).unwrap();
        let folder = &out.outputs[0];
        assert_eq!(folder.file_name().unwrap(), "book-pages");
        let mut names: Vec<_> = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["book-01.pdf", "book-02.pdf", "book-03.pdf"]);
        assert_eq!(texts(&folder.join("book-02.pdf")), ["book page 2"]);
        // Pages stand alone: the inherited size and fonts came with them.
        let one = Document::load(folder.join("book-03.pdf")).unwrap();
        let page = one.get_dictionary(*one.get_pages().get(&1).unwrap()).unwrap();
        assert!(page.has(b"MediaBox") && page.has(b"Resources"));
    }

    #[test]
    fn split_refuses_one_page() {
        let dir = TempDir::new("pdf-split-one");
        let a = dir.path("single.pdf");
        make_pdf(&a, "s", 1);
        assert_eq!(run_now("pdf.split", &[a], json!({})).unwrap_err(), Fail::Msg("This PDF has only one page.".into()));
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1, "no half made folder is left");
    }

    #[test]
    fn page_lists() {
        assert_eq!(parse_pages("1-3, 7", 10).unwrap(), [1, 2, 3, 7]);
        assert_eq!(parse_pages("7,1-3,2", 10).unwrap(), [1, 2, 3, 7]);
        assert_eq!(parse_pages("8-", 10).unwrap(), [8, 9, 10]);
        assert_eq!(parse_pages("-2", 10).unwrap(), [1, 2]);
        assert_eq!(parse_pages("9-20", 10).unwrap(), [9, 10]);
        assert_eq!(parse_pages(" 4 ", 10).unwrap(), [4]);
        assert!(parse_pages("", 10).is_err());
        assert!(parse_pages("x", 10).is_err());
        assert!(parse_pages("3-1", 10).is_err());
        assert!(parse_pages("0", 10).is_err());
        assert_eq!(parse_pages("12", 10).unwrap_err(), Fail::Msg("This PDF has only 10 pages.".into()));
    }

    #[test]
    fn pick_keeps_named_pages() {
        let dir = TempDir::new("pdf-pick");
        let a = dir.path("book.pdf");
        make_pdf(&a, "book", 5);
        let out = run_now("pdf.pick", &[a.clone()], json!({ "pages": "2, 4-5" })).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "book-picked.pdf");
        assert_eq!(texts(&out.outputs[0]), ["book page 2", "book page 4", "book page 5"]);
        assert_eq!(out.note.as_deref(), Some("3 pages of 5"));
        assert!(run_now("pdf.pick", &[a], json!({ "pages": "" })).is_err());
    }

    #[test]
    fn rotate_turns_every_page() {
        let dir = TempDir::new("pdf-rotate");
        let a = dir.path("doc.pdf");
        make_pdf(&a, "doc", 2);
        let out = run_now("pdf.rotate", &[a.clone()], json!({ "turn": "90" })).unwrap();
        let again = run_now("pdf.rotate", &[out.outputs[0].clone()], json!({ "turn": "270" })).unwrap();
        let angle = |p: &Path| {
            let d = Document::load(p).unwrap();
            let id = *d.get_pages().get(&2).unwrap();
            d.get_dictionary(id).unwrap().get(b"Rotate").and_then(Object::as_i64).unwrap_or(0)
        };
        assert_eq!(angle(&a), 0);
        assert_eq!(angle(&out.outputs[0]), 90);
        assert_eq!(angle(&again.outputs[0]), 0);
        assert_eq!(texts(&out.outputs[0]), ["doc page 1", "doc page 2"]);
        assert_eq!(again.outputs[0].file_name().unwrap(), "doc-rotated-rotated.pdf");
    }

    /// A PDF whose only page shows one large picture, stored as a high quality JPEG or raw.
    fn make_scan(path: &Path, as_jpeg: bool) {
        let img = image::DynamicImage::ImageRgb8(noisy(2000, 1400));
        let dict = |filter: Option<&str>| {
            let mut d = dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "Width" => 2000, "Height" => 1400,
                "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8,
            };
            if let Some(f) = filter {
                d.set("Filter", f);
            }
            d
        };
        let stream = if as_jpeg {
            Stream::new(dict(Some("DCTDecode")), images::encode_jpeg(&img, 97).unwrap()).with_compression(false)
        } else {
            let mut s = Stream::new(dict(None), img.to_rgb8().into_raw());
            s.compress().unwrap();
            s
        };
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let image_id = doc.add_object(stream);
        let content_id = doc.add_object(Stream::new(dictionary! {}, b"q 595 0 0 416 0 0 cm /Im0 Do Q".to_vec()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 416.into()],
            "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => image_id } },
        });
        finish_document(&mut doc, pages_id, &[page_id]);
        doc.save(path).unwrap();
    }

    fn only_image(path: &Path) -> (i64, i64, Vec<u8>) {
        let doc = Document::load(path).unwrap();
        let s = doc.objects.values().filter_map(|o| o.as_stream().ok()).find(|s| s.dict.get(b"Subtype").and_then(Object::as_name).map(|n| n == b"Image").unwrap_or(false)).unwrap();
        (s.dict.get(b"Width").unwrap().as_i64().unwrap(), s.dict.get(b"Height").unwrap().as_i64().unwrap(), s.content.clone())
    }

    #[test]
    fn shrink_recompresses_pictures() {
        let dir = TempDir::new("pdf-shrink");
        for (name, as_jpeg) in [("scan-jpeg.pdf", true), ("scan-raw.pdf", false)] {
            let a = dir.path(name);
            make_scan(&a, as_jpeg);
            let before = std::fs::metadata(&a).unwrap().len();
            let out = run_now("pdf.shrink", &[a.clone()], json!({ "level": "balanced" })).unwrap();
            let after = std::fs::metadata(&out.outputs[0]).unwrap().len();
            assert_eq!(out.saved, Some((before, after)));
            assert!(after * 2 < before, "{name}: {before} to {after}");
            let (w, h, bytes) = only_image(&out.outputs[0]);
            assert_eq!((w, h), (1600, 1120), "scaled down to the level's longest side");
            let decoded = image::load_from_memory(&bytes).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (1600, 1120));
            assert_eq!(page_count(&out.outputs[0]), Some(1));
        }
    }

    #[test]
    fn shrink_says_when_there_is_nothing_to_gain() {
        let dir = TempDir::new("pdf-shrink-none");
        let a = dir.path("text.pdf");
        make_pdf(&a, "words", 2);
        // Shrink once; the result cannot be shrunk again.
        let small = match run_now("pdf.shrink", &[a.clone()], json!({})) {
            Ok(out) => out.outputs[0].clone(),
            Err(_) => a.clone(),
        };
        let files_before = std::fs::read_dir(&dir.0).unwrap().count();
        assert_eq!(run_now("pdf.shrink", &[small], json!({})).unwrap_err(), Fail::Msg("This PDF is already as small as I can make it.".into()));
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), files_before, "nothing is left behind");
    }

    #[test]
    fn merge_and_shrink_reports_savings() {
        let dir = TempDir::new("pdf-merge-shrink");
        let (a, b) = (dir.path("a.pdf"), dir.path("b.pdf"));
        make_scan(&a, true);
        make_pdf(&b, "b", 1);
        let out = run_now("pdf.merge_shrink", &[a, b], json!({ "level": "small" })).unwrap();
        let (before, after) = out.saved.unwrap();
        assert!(after < before / 2);
        assert_eq!(page_count(&out.outputs[0]), Some(2));
        assert_eq!(only_image(&out.outputs[0]).0, 1100);
    }

    #[test]
    fn pictures_become_a_pdf() {
        let dir = TempDir::new("pdf-from-images");
        let (jpg, png) = (dir.path("scan 2.jpg"), dir.path("scan 1.png"));
        std::fs::write(&jpg, images::encode_jpeg(&image::DynamicImage::ImageRgb8(noisy(300, 200)), 90).unwrap()).unwrap();
        image::RgbaImage::from_pixel(100, 200, image::Rgba([10, 200, 30, 128])).save(&png).unwrap();
        let jpg_bytes = std::fs::read(&jpg).unwrap();
        let out = run_now("img.pdf", &[jpg.clone(), png], json!({})).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "scan 1.pdf");
        let doc = Document::load(&out.outputs[0]).unwrap();
        let pages = doc.get_pages();
        assert_eq!(pages.len(), 2);
        let size = |n: u32| {
            let b = doc.get_dictionary(pages[&n]).unwrap().get(b"MediaBox").unwrap().as_array().unwrap().clone();
            (b[2].as_float().unwrap().round(), b[3].as_float().unwrap().round())
        };
        assert_eq!(size(1), (421.0, 842.0), "the tall PNG comes first by name");
        assert_eq!(size(2), (842.0, 561.0));
        // The JPEG went in untouched.
        assert!(doc.objects.values().filter_map(|o| o.as_stream().ok()).any(|s| s.content == jpg_bytes));
    }

    #[test]
    fn text_is_read_page_by_page() {
        let dir = TempDir::new("pdf-text");
        let a = dir.path("words.pdf");
        make_pdf(&a, "the quick brown fox jumps", 2);
        let out = run_now("pdf.text", &[a], json!({})).unwrap();
        assert_eq!(out.text.as_deref(), Some("the quick brown fox jumps page 1\n\nthe quick brown fox jumps page 2"));
        assert_eq!(out.note.as_deref(), Some("14 words copied"));
        assert!(out.outputs.is_empty());
    }

    #[test]
    fn broken_and_locked_pdfs_fail_plainly() {
        let dir = TempDir::new("pdf-bad");
        let bad = dir.path("bad.pdf");
        std::fs::write(&bad, b"%PDF-1.4\nnot really a pdf").unwrap();
        assert_eq!(run_now("pdf.rotate", &[bad], json!({})).unwrap_err(), Fail::Msg(BROKEN.into()));

        let locked = dir.path("locked.pdf");
        make_pdf(&locked, "secret", 1);
        let mut doc = Document::load(&locked).unwrap();
        doc.trailer.set("ID", vec![Object::string_literal("0123456789abcdef"), Object::string_literal("0123456789abcdef")]);
        let version = lopdf::EncryptionVersion::V2 {
            document: &doc,
            owner_password: "owner",
            user_password: "user",
            key_length: 128,
            permissions: lopdf::Permissions::all(),
        };
        let state = lopdf::EncryptionState::try_from(version).unwrap();
        doc.encrypt(&state).unwrap();
        doc.save(&locked).unwrap();
        assert_eq!(run_now("pdf.split", &[locked.clone()], json!({})).unwrap_err(), Fail::Msg(PROTECTED.into()));
        assert_eq!(run_now("pdf.merge", &[locked.clone(), locked], json!({})).unwrap_err(), Fail::Msg(PROTECTED.into()));
    }
}
