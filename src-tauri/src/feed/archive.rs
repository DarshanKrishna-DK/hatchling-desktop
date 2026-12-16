//! Archives: open ZIP, 7z, TAR, TAR.GZ and GZ files into a new folder, and pack files or a
//! folder into a TAR.GZ.
//!
//! Opening is careful: names that climb out of the new folder or start at a drive are left
//! out, links are left out, and an archive that unpacks to too much, or holds too many files,
//! is refused before (or as soon as) it shows. Nothing next to the archive is replaced: all
//! goes into a new folder, which only gets its name once everything is out.

// The coordinator wires these into the actions list; until then only the tests reach them.

use super::naming::{self, Pending};
use super::{Ctx, Fail, Outcome, Res, fail, file_name, folder};
use std::cell::Cell;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

/// Refuse to unpack more than this (a guard against archive bombs).
const MAX_BYTES: u64 = 50 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 200_000;
/// Stop walking a folder to pack after this many files.
const MAX_WALK: usize = 400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArchiveKind {
    Zip,
    SevenZ,
    Tar,
    TarGz,
    /// One file packed with gzip.
    Gz,
}

/// What kind of archive this is, by its first bytes. `head` should be at least the first
/// 8 KB. A ZIP may also be an office file or the like: look closer before offering Unzip.
pub fn sniff(head: &[u8]) -> Option<ArchiveKind> {
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        return Some(ArchiveKind::Zip);
    }
    if head.starts_with(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) {
        return Some(ArchiveKind::SevenZ);
    }
    if head.starts_with(&[0x1F, 0x8B]) {
        // A TAR inside? Unpack the start and look for the TAR mark.
        let mut first = [0u8; 512];
        let mut gz = flate2::read::GzDecoder::new(head);
        let mut n = 0;
        while n < first.len() {
            match gz.read(&mut first[n..]) {
                Ok(0) | Err(_) => break,
                Ok(k) => n += k,
            }
        }
        return Some(if n >= 262 && is_tar(&first[..n]) { ArchiveKind::TarGz } else { ArchiveKind::Gz });
    }
    if is_tar(head) {
        return Some(ArchiveKind::Tar);
    }
    None
}

fn is_tar(head: &[u8]) -> bool {
    head.len() >= 262 && &head[257..262] == b"ustar"
}

pub fn kind_of(input: &Path) -> Option<ArchiveKind> {
    let mut head = vec![0u8; 8192];
    let n = std::fs::File::open(input).and_then(|mut f| f.read(&mut head)).ok()?;
    sniff(&head[..n])
}

/// A safe place under `root` for a name from an archive: only plain parts, no `..`, no drive
/// or root, nothing Windows does not allow. None when the name tries to get out.
fn inside(root: &Path, name: &Path) -> Option<PathBuf> {
    let mut out = root.to_path_buf();
    let mut any = false;
    for part in name.components() {
        match part {
            Component::Normal(p) => {
                let s = p.to_string_lossy();
                if s.contains([':', '<', '>', '"', '|', '?', '*']) || s.trim_end_matches(['.', ' ']).is_empty() {
                    return None;
                }
                out.push(p);
                any = true;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    any.then_some(out)
}

/// Counts what is read through it, to show progress through the archive file.
struct Counting<R> {
    inner: R,
    read: Rc<Cell<u64>>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read.set(self.read.get() + n as u64);
        Ok(n)
    }
}

fn units(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

// ---------- Opening ----------

/// Open an archive into a new folder next to it (or a GZ into the one file inside it).
pub fn open(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    match kind_of(input) {
        Some(ArchiveKind::Zip) => folder::unzip(input, ctx),
        Some(ArchiveKind::SevenZ) => open_7z(input, ctx),
        Some(ArchiveKind::Tar) => open_tar(input, false, ctx),
        Some(ArchiveKind::TarGz) => open_tar(input, true, ctx),
        Some(ArchiveKind::Gz) => gunzip(input, ctx),
        None => fail("This is not an archive I can open."),
    }
}

/// The name of the new folder: the archive's name without .tar.gz, .tgz, .tar or .7z.
fn folder_name(input: &Path) -> String {
    let name = file_name(input);
    let lower = name.to_ascii_lowercase();
    for tail in [".tar.gz", ".tgz", ".tar", ".7z", ".gz", ".zip"] {
        if lower.ends_with(tail) && lower.len() > tail.len() {
            return name[..name.len() - tail.len()].to_string();
        }
    }
    naming::stem(input)
}

fn open_tar(input: &Path, gz: bool, ctx: &Ctx) -> Res<Outcome> {
    let bad = || Fail::Msg("I could not open this archive. It may be damaged.".into());
    let total = std::fs::metadata(input)?.len().max(1);
    let read = Rc::new(Cell::new(0u64));
    let file = Counting { inner: std::io::BufReader::new(std::fs::File::open(input)?), read: read.clone() };
    let reader: Box<dyn Read> = if gz { Box::new(flate2::read::GzDecoder::new(file)) } else { Box::new(file) };
    let mut archive = tar::Archive::new(reader);
    let folder = Pending::dir(&ctx.dir_for(input), &folder_name(input))?;
    let root = folder.path().to_path_buf();
    let (mut files, mut entries, mut skipped) = (0usize, 0usize, 0usize);
    let mut written = 0u64;
    let mut buf = vec![0u8; 256 * 1024];
    for entry in archive.entries().map_err(|_| bad())? {
        let mut entry = entry.map_err(|_| bad())?;
        entries += 1;
        if entries > MAX_ENTRIES {
            return fail("This archive has too many files inside.");
        }
        let kind = entry.header().entry_type();
        let name = entry.path().map_err(|_| bad())?.into_owned();
        let Some(dest) = inside(&root, &name) else {
            skipped += 1;
            continue;
        };
        if kind.is_dir() {
            std::fs::create_dir_all(&dest)?;
            continue;
        }
        // Links, devices and the like are left out; only plain files come out.
        if !(kind.is_file() || kind == tar::EntryType::Continuous) {
            skipped += usize::from(!kind.is_pax_global_extensions() && !kind.is_pax_local_extensions() && !kind.is_gnu_longname() && !kind.is_gnu_longlink());
            continue;
        }
        if written.saturating_add(entry.size()) > MAX_BYTES {
            return fail("This archive unpacks to more than 50 GB. That is too much for me.");
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::io::BufWriter::new(std::fs::File::create(&dest)?);
        loop {
            let n = entry.read(&mut buf).map_err(|_| bad())?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            written += n as u64;
            if written > MAX_BYTES {
                return fail("This archive unpacks to more than 50 GB. That is too much for me.");
            }
            ctx.tick(read.get() as f32 / total as f32 * 0.98, &format!("File {}", files + 1))?;
        }
        out.flush()?;
        files += 1;
    }
    ctx.check()?;
    if files == 0 && skipped == 0 && entries == 0 {
        return fail("This archive is empty.");
    }
    let mut note = format!("{} unpacked", units(files, "file", "files"));
    if skipped > 0 {
        note.push_str(&format!(". {} left out to keep you safe", units(skipped, "item", "items")));
    }
    Ok(Outcome { outputs: vec![folder.commit()?], note: Some(note), ..Default::default() })
}

fn open_7z(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    use sevenz_rust2::{ExtractLimits, default_entry_extract_fn, decompress_with_extract_fn_and_limits};
    let folder = Pending::dir(&ctx.dir_for(input), &folder_name(input))?;
    let root = folder.path().to_path_buf();
    let total = std::fs::metadata(input)?.len().max(1);
    let limits = ExtractLimits::new().max_total_size(MAX_BYTES).max_entries(MAX_ENTRIES);
    let (mut files, mut skipped) = (0usize, 0usize);
    let mut written = 0u64;
    let mut stopped: Option<Fail> = None;
    let result = decompress_with_extract_fn_and_limits(std::fs::File::open(input)?, &root, limits, |entry, reader, _| {
        if let Err(e) = ctx.check() {
            stopped = Some(e);
            return Err(sevenz_rust2::Error::Other("stopped".into()));
        }
        let Some(dest) = inside(&root, Path::new(&entry.name().replace('\\', "/"))) else {
            skipped += 1;
            // Read past it so the next entry can be read.
            std::io::copy(reader, &mut std::io::sink())?;
            return Ok(true);
        };
        if !entry.is_directory() {
            files += 1;
            written += entry.size();
            let _ = ctx.tick((written as f32 / (total as f32 * 4.0)).min(0.95), &format!("File {files}"));
        }
        default_entry_extract_fn(entry, reader, &dest)
    });
    if let Some(stop) = stopped {
        return Err(stop);
    }
    if let Err(e) = result {
        let m = e.to_string().to_lowercase();
        return fail(if m.contains("password") {
            "This 7z is password protected."
        } else if m.contains("limit") || m.contains("too many") || m.contains("exceed") {
            "This 7z unpacks to more than I can hold. I stopped."
        } else {
            "I could not open this 7z. It may be damaged."
        });
    }
    ctx.check()?;
    let mut note = format!("{} unpacked", units(files, "file", "files"));
    if skipped > 0 {
        note.push_str(&format!(". {} left out to keep you safe", units(skipped, "item", "items")));
    }
    Ok(Outcome { outputs: vec![folder.commit()?], note: Some(note), ..Default::default() })
}

/// A GZ holds one file: unpack it next to the archive, under the name stored inside or the
/// archive's name without .gz.
fn gunzip(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    let bad = || Fail::Msg("I could not open this file. It may be damaged.".into());
    let total = std::fs::metadata(input)?.len().max(1);
    let read = Rc::new(Cell::new(0u64));
    let file = Counting { inner: std::io::BufReader::new(std::fs::File::open(input)?), read: read.clone() };
    let mut gz = flate2::read::MultiGzDecoder::new(file);
    let stored = gz.header().and_then(|h| h.filename()).map(|n| String::from_utf8_lossy(n).into_owned());
    // Only a plain name is used; anything with folders in it falls back.
    let name = stored
        .and_then(|n| Path::new(&n.replace('\\', "/")).file_name().map(|f| f.to_string_lossy().into_owned()))
        .filter(|n| inside(Path::new("x"), Path::new(n)).is_some())
        .unwrap_or_else(|| folder_name(input));
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() && e.len() <= 8 => (s.to_string(), e.to_string()),
        _ => (name.clone(), String::new()),
    };
    let pending = Pending::file(&ctx.dir_for(input), &stem, &ext)?;
    let mut out = std::io::BufWriter::new(std::fs::File::create(pending.path())?);
    let mut buf = vec![0u8; 256 * 1024];
    let mut written = 0u64;
    loop {
        let n = gz.read(&mut buf).map_err(|_| bad())?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        written += n as u64;
        if written > MAX_BYTES {
            return fail("This file unpacks to more than 50 GB. That is too much for me.");
        }
        ctx.tick(read.get() as f32 / total as f32 * 0.98, "Unpacking")?;
    }
    out.flush()?;
    drop(out);
    let path = pending.commit()?;
    Ok(Outcome { outputs: vec![path], saved: None, note: Some(format!("{} unpacked", super::human_size(written))), ..Default::default() })
}

// ---------- Packing ----------

/// Files under `root` (links are not followed) and the folders with nothing in them.
fn walk(root: &Path, ctx: &Ctx) -> Res<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut files = Vec::new();
    let mut empty = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        ctx.check()?;
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        let mut any = false;
        for entry in read.flatten() {
            any = true;
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                files.push(entry.path());
                if files.len() >= MAX_WALK {
                    return fail("That folder has too many files for one archive.");
                }
            }
        }
        if !any {
            empty.push(dir);
        }
    }
    Ok((files, empty))
}

fn tar_name(base: &Path, path: &Path) -> String {
    path.strip_prefix(base).unwrap_or(path).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// Pack files, or a folder with everything in it, into one TAR.GZ.
pub fn make_tar_gz(inputs: &[PathBuf], ctx: &Ctx) -> Res<Outcome> {
    let Some(first) = inputs.first() else { return fail("There is nothing to pack.") };
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    let mut dirs: Vec<String> = Vec::new();
    for input in inputs {
        let base = input.parent().unwrap_or(Path::new("")).to_path_buf();
        if input.is_dir() {
            let (found, empty) = walk(input, ctx)?;
            dirs.extend(empty.iter().map(|d| tar_name(&base, d)));
            files.extend(found.into_iter().map(|p| {
                let name = tar_name(&base, &p);
                (p, name)
            }));
        } else {
            files.push((input.clone(), file_name(input)));
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    let total: u64 = files.iter().filter_map(|(p, _)| std::fs::metadata(p).ok()).map(|m| m.len()).sum::<u64>().max(1);

    let stem = if inputs.len() == 1 && first.is_dir() { file_name(first) } else { naming::stem(first) };
    let pending = Pending::file(&ctx.dir_for(first), &stem, "tar.gz")?;
    let bad = |_| Fail::Msg("I could not write the archive.".to_string());
    let gz = flate2::write::GzEncoder::new(std::io::BufWriter::new(std::fs::File::create(pending.path())?), flate2::Compression::default());
    let mut builder = tar::Builder::new(gz);
    builder.mode(tar::HeaderMode::Deterministic);
    for d in &dirs {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Directory);
        header.set_size(0);
        header.set_mode(0o755);
        builder.append_data(&mut header, format!("{d}/"), std::io::empty()).map_err(bad)?;
    }
    let done = Rc::new(Cell::new(0u64));
    for (i, (path, name)) in files.iter().enumerate() {
        let meta = std::fs::metadata(path)?;
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(meta.len());
        header.set_mode(0o644);
        let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
        header.set_mtime(mtime);
        let reader = Counting { inner: std::fs::File::open(path)?, read: done.clone() };
        // Progress as the file streams in: a reader that checks for a cancel as it goes.
        let checked = Checked { inner: reader, ctx, done: done.clone(), total, label: format!("File {} of {}", i + 1, files.len()) };
        builder.append_data(&mut header, name, checked).map_err(|e| if e.kind() == std::io::ErrorKind::Interrupted { Fail::Cancelled } else { bad(e) })?;
        ctx.check()?;
    }
    let gz = builder.into_inner().map_err(bad)?;
    let mut inner = gz.finish().map_err(bad)?;
    inner.flush()?;
    drop(inner);
    let path = pending.commit()?;
    let after = std::fs::metadata(&path)?.len();
    Ok(Outcome {
        outputs: vec![path],
        saved: Some((total, after)).filter(|(b, a)| a < b),
        note: Some(format!("{} inside", units(files.len(), "file", "files"))),
        ..Default::default()
    })
}

/// A reader that reports progress and stops when the job is cancelled.
struct Checked<'a, R> {
    inner: R,
    ctx: &'a Ctx<'a>,
    done: Rc<Cell<u64>>,
    total: u64,
    label: String,
}

impl<R: Read> Read for Checked<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.ctx.tick(self.done.get() as f32 / self.total as f32, &self.label).is_err() {
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled"));
        }
        self.inner.read(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::TempDir;
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn with_ctx<T>(f: impl FnOnce(&Ctx) -> T) -> T {
        let cancel = AtomicBool::new(false);
        let progress = |_: f32, _: &str| {};
        f(&Ctx { cancel: &cancel, progress: &progress, out_dir: None })
    }

    fn sample(dir: &TempDir) -> PathBuf {
        let src = dir.path("photos");
        std::fs::create_dir_all(src.join("trip/day 1")).unwrap();
        std::fs::create_dir_all(src.join("empty")).unwrap();
        std::fs::write(src.join("a.txt"), "alpha").unwrap();
        std::fs::write(src.join("trip/day 1/b.txt"), "beta ".repeat(1000)).unwrap();
        src
    }

    fn check_tree(out: &Path) {
        assert_eq!(std::fs::read_to_string(out.join("photos/a.txt")).unwrap(), "alpha");
        assert_eq!(std::fs::read_to_string(out.join("photos/trip/day 1/b.txt")).unwrap(), "beta ".repeat(1000));
        assert!(out.join("photos/empty").is_dir());
    }

    #[test]
    fn kinds_by_first_bytes() {
        assert_eq!(sniff(b"PK\x03\x04rest"), Some(ArchiveKind::Zip));
        assert_eq!(sniff(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C, 0, 4]), Some(ArchiveKind::SevenZ));
        let mut tar = vec![0u8; 512];
        tar[257..262].copy_from_slice(b"ustar");
        assert_eq!(sniff(&tar), Some(ArchiveKind::Tar));
        let gz = |bytes: &[u8]| {
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            e.write_all(bytes).unwrap();
            e.finish().unwrap()
        };
        assert_eq!(sniff(&gz(&tar)), Some(ArchiveKind::TarGz));
        assert_eq!(sniff(&gz(b"just one file")), Some(ArchiveKind::Gz));
        assert_eq!(sniff(b"hello"), None);
    }

    #[test]
    fn tar_gz_is_packed_and_opened() {
        let dir = TempDir::new("arch-tgz");
        let src = sample(&dir);
        let made = with_ctx(|c| make_tar_gz(&[src.clone()], c)).unwrap();
        assert_eq!(made.outputs[0].file_name().unwrap(), "photos.tar.gz");
        assert_eq!(made.note.as_deref(), Some("2 files inside"));
        assert_eq!(kind_of(&made.outputs[0]), Some(ArchiveKind::TarGz));
        // A second one never replaces the first.
        let again = with_ctx(|c| make_tar_gz(&[src.clone()], c)).unwrap();
        assert_eq!(again.outputs[0].file_name().unwrap(), "photos-1.tar.gz");

        let opened = with_ctx(|c| open(&made.outputs[0], c)).unwrap();
        let out = &opened.outputs[0];
        assert_eq!(out.file_name().unwrap(), "photos-1", "the folder next to it is taken");
        assert_eq!(opened.note.as_deref(), Some("2 files unpacked"));
        check_tree(out);
    }

    #[test]
    fn plain_tar_and_single_gz() {
        let dir = TempDir::new("arch-tar");
        let tar_path = dir.path("box.tar");
        let mut b = tar::Builder::new(std::fs::File::create(&tar_path).unwrap());
        let mut h = tar::Header::new_gnu();
        h.set_size(5);
        h.set_mode(0o644);
        b.append_data(&mut h, "inner/hello.txt", &b"hello"[..]).unwrap();
        b.into_inner().unwrap();
        assert_eq!(kind_of(&tar_path), Some(ArchiveKind::Tar));
        let out = with_ctx(|c| open(&tar_path, c)).unwrap().outputs.remove(0);
        assert_eq!(out.file_name().unwrap(), "box");
        assert_eq!(std::fs::read_to_string(out.join("inner/hello.txt")).unwrap(), "hello");

        let gz_path = dir.path("data.csv.gz");
        let mut e = flate2::write::GzEncoder::new(std::fs::File::create(&gz_path).unwrap(), flate2::Compression::default());
        e.write_all(b"a,b\n1,2\n").unwrap();
        e.finish().unwrap();
        let done = with_ctx(|c| open(&gz_path, c)).unwrap();
        assert_eq!(done.outputs[0].file_name().unwrap(), "data.csv");
        assert_eq!(std::fs::read_to_string(&done.outputs[0]).unwrap(), "a,b\n1,2\n");
    }

    #[test]
    fn names_that_climb_out_are_left_out() {
        let dir = TempDir::new("arch-evil");
        let tar_path = dir.path("evil.tar");
        let mut b = tar::Builder::new(Vec::new());
        // The tar crate refuses to write such names, so write the header by hand.
        for (name, body) in [(&b"../escaped.txt"[..], &b"bad"[..]), (b"/abs.txt", b"bad"), (b"ok/fine.txt", b"good")] {
            let mut h = tar::Header::new_ustar();
            h.as_ustar_mut().unwrap().name[..name.len()].copy_from_slice(name);
            h.set_size(body.len() as u64);
            h.set_mode(0o644);
            h.set_entry_type(tar::EntryType::Regular);
            h.set_cksum();
            b.append(&h, body).unwrap();
        }
        // A link that would point outside is left out too.
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        h.set_link_name("../../etc").unwrap();
        b.append_data(&mut h, "link", std::io::empty()).unwrap();
        std::fs::write(&tar_path, b.into_inner().unwrap()).unwrap();

        let done = with_ctx(|c| open(&tar_path, c)).unwrap();
        let out = &done.outputs[0];
        assert_eq!(std::fs::read_to_string(out.join("ok/fine.txt")).unwrap(), "good");
        assert!(!dir.path("escaped.txt").exists() && !out.join("escaped.txt").exists() && !out.join("link").exists());
        assert!(!Path::new("/abs.txt").exists());
        assert_eq!(done.note.as_deref(), Some("1 file unpacked. 3 items left out to keep you safe"));
        assert!(inside(Path::new("r"), Path::new("C:/x")).is_none());
        assert!(inside(Path::new("r"), Path::new("a/../../b")).is_none());
        assert!(inside(Path::new("r"), Path::new("a:b")).is_none());
        assert_eq!(inside(Path::new("r"), Path::new("./a/b")), Some(PathBuf::from("r/a/b")));
    }

    #[test]
    fn seven_z_is_opened() {
        let dir = TempDir::new("arch-7z");
        let src = sample(&dir);
        let seven = dir.path("photos.7z");
        sevenz_rust2::compress_to_path(&src, &seven).unwrap();
        assert_eq!(kind_of(&seven), Some(ArchiveKind::SevenZ));
        let done = with_ctx(|c| open(&seven, c)).unwrap();
        let out = &done.outputs[0];
        assert_eq!(out.file_name().unwrap(), "photos-1");
        // 7-Zip keeps the names below the folder that was packed.
        assert_eq!(std::fs::read_to_string(out.join("a.txt")).unwrap(), "alpha");
        assert_eq!(std::fs::read_to_string(out.join("trip/day 1/b.txt")).unwrap(), "beta ".repeat(1000));
        assert_eq!(done.note.as_deref(), Some("2 files unpacked"));

        // Not a 7z inside, though it says so: refused plainly, and nothing is left behind.
        let fake = dir.path("fake.7z");
        std::fs::write(&fake, [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C, 0, 4, 1, 2, 3]).unwrap();
        assert!(matches!(with_ctx(|c| open(&fake, c)), Err(Fail::Msg(_))));
        assert!(!dir.path("fake").exists());
    }

    #[test]
    fn zip_goes_through_unzip_and_cancel_stops() {
        let dir = TempDir::new("arch-zip");
        let src = sample(&dir);
        let zip = with_ctx(|c| folder::zip(&[src.clone()], c)).unwrap().outputs.remove(0);
        let out = with_ctx(|c| open(&zip, c)).unwrap().outputs.remove(0);
        check_tree(&out);

        let cancel = AtomicBool::new(true);
        let progress = |_: f32, _: &str| {};
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        let before = std::fs::read_dir(&dir.0).unwrap().count();
        assert_eq!(make_tar_gz(&[src], &ctx).unwrap_err(), Fail::Cancelled);
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), before, "nothing was left behind");
    }
}
