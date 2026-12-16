//! Folder chores: zip, unzip, find duplicates and see what takes space.
//!
//! Nothing here deletes or moves anything. Duplicates and sizes are reported; what to do
//! about them is up to the user.

use super::naming::{self, Pending};
use super::{Ctx, Fail, Outcome, Report, Res, Row, fail, file_name, hash, human_size};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Refuse to unpack more than this (a guard against zip bombs).
const MAX_UNZIP_BYTES: u64 = 50 * 1024 * 1024 * 1024;
const MAX_UNZIP_ENTRIES: usize = 200_000;
/// Stop walking a folder after this many files and say so.
const MAX_WALK: usize = 400_000;

struct Entry {
    path: PathBuf,
    size: u64,
}

/// Every file under `root` (links are not followed). Returns false as the second value if the
/// walk was cut short.
fn walk(root: &Path, ctx: &Ctx, mut dirs: Option<&mut Vec<PathBuf>>) -> Res<(Vec<Entry>, bool)> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        ctx.check()?;
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        for entry in read.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if let Some(d) = dirs.as_deref_mut() {
                    d.push(entry.path());
                }
                stack.push(entry.path());
            } else if ft.is_file() {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                files.push(Entry { path: entry.path(), size });
                if files.len() >= MAX_WALK {
                    return Ok((files, false));
                }
            }
        }
    }
    Ok((files, true))
}

// ---------- Zip ----------

fn zip_name(base: &Path, path: &Path) -> String {
    path.strip_prefix(base).unwrap_or(path).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

pub fn zip(inputs: &[PathBuf], ctx: &Ctx) -> Res<Outcome> {
    use zip::write::SimpleFileOptions;
    let first = &inputs[0];
    // (path on disk, name in the zip). Folders keep their own name as the top level.
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    let mut empty_dirs: Vec<String> = Vec::new();
    for input in inputs {
        let base = input.parent().unwrap_or(Path::new("")).to_path_buf();
        if input.is_dir() {
            let mut dirs = vec![input.clone()];
            let (found, complete) = walk(input, ctx, Some(&mut dirs))?;
            if !complete {
                return fail("That folder has too many files for one zip.");
            }
            for d in dirs {
                if std::fs::read_dir(&d).map(|mut r| r.next().is_none()).unwrap_or(false) {
                    empty_dirs.push(zip_name(&base, &d));
                }
            }
            files.extend(found.into_iter().map(|e| {
                let name = zip_name(&base, &e.path);
                (e.path, name)
            }));
        } else {
            files.push((input.clone(), file_name(input)));
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    let total: u64 = files.iter().filter_map(|(p, _)| std::fs::metadata(p).ok()).map(|m| m.len()).sum::<u64>().max(1);

    let stem = if inputs.len() == 1 && first.is_dir() { file_name(first) } else { naming::stem(first) };
    let pending = Pending::file(&ctx.dir_for(first), &stem, "zip")?;
    let mut writer = zip::ZipWriter::new(std::io::BufWriter::new(std::fs::File::create(pending.path())?));
    let zip_fail = |_| Fail::Msg("I could not write the zip file.".to_string());
    let mut done = 0u64;
    let mut buf = vec![0u8; 256 * 1024];
    for dir in &empty_dirs {
        writer.add_directory(dir.as_str(), SimpleFileOptions::default()).map_err(zip_fail)?;
    }
    for (i, (path, name)) in files.iter().enumerate() {
        let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        // Already compressed kinds are stored as they are: trying again only costs time.
        let stored = matches!(
            path.extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref(),
            Some("jpg" | "jpeg" | "png" | "webp" | "gif" | "mp4" | "mov" | "mkv" | "mp3" | "m4a" | "zip" | "7z" | "rar" | "gz" | "docx" | "xlsx" | "pptx")
        );
        let options = SimpleFileOptions::default()
            .compression_method(if stored { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated })
            .large_file(size >= u32::MAX as u64);
        writer.start_file(name.as_str(), options).map_err(zip_fail)?;
        let mut file = std::fs::File::open(path)?;
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
            done += n as u64;
            ctx.tick(done as f32 / total as f32, &format!("File {} of {}", i + 1, files.len()))?;
        }
    }
    let mut inner = writer.finish().map_err(zip_fail)?;
    inner.flush()?;
    drop(inner);
    let path = pending.commit()?;
    let after = std::fs::metadata(&path)?.len();
    Ok(Outcome {
        outputs: vec![path],
        saved: Some((total, after)).filter(|(b, a)| a < b),
        note: Some(if files.len() == 1 { "1 file inside".into() } else { format!("{} files inside", files.len()) }),
        ..Default::default()
    })
}

pub fn unzip(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    let bad = |_| Fail::Msg("I could not open this zip. It may be damaged.".to_string());
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(input)?)).map_err(bad)?;
    let count = archive.len();
    if count == 0 {
        return fail("This zip is empty.");
    }
    if count > MAX_UNZIP_ENTRIES {
        return fail("This zip has too many files inside.");
    }
    // Look before unpacking: total size, locked entries.
    let mut total = 0u64;
    for i in 0..count {
        let file = match archive.by_index(i) {
            Ok(f) => f,
            Err(zip::result::ZipError::UnsupportedArchive(m)) if m.to_lowercase().contains("password") => return fail("This zip is password protected."),
            Err(e) => return Err(bad(e)),
        };
        if file.encrypted() {
            return fail("This zip is password protected.");
        }
        total = total.saturating_add(file.size());
    }
    if total > MAX_UNZIP_BYTES {
        return fail("This zip unpacks to more than 50 GB. That is too much for me.");
    }

    let folder = Pending::dir(&ctx.dir_for(input), &naming::stem(input))?;
    let root = folder.path().to_path_buf();
    let mut done = 0u64;
    let mut written = 0usize;
    let mut buf = vec![0u8; 256 * 1024];
    for i in 0..count {
        let mut file = archive.by_index(i).map_err(bad)?;
        // Names that try to climb out of the folder are skipped.
        let Some(rel) = file.enclosed_name() else { continue };
        if file.is_symlink() {
            continue;
        }
        let dest = root.join(rel);
        if file.is_dir() {
            std::fs::create_dir_all(&dest)?;
            continue;
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::io::BufWriter::new(std::fs::File::create(&dest)?);
        loop {
            let n = file.read(&mut buf).map_err(|_| Fail::Msg("I could not open this zip. It may be damaged.".into()))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            done += n as u64;
            // The header's size can lie: stop if the real data runs far past it.
            if done > total.saturating_add(1024 * 1024).saturating_mul(2) {
                return fail("This zip is not what it says it is. I stopped.");
            }
            ctx.tick(done as f32 / total.max(1) as f32, &format!("File {} of {count}", i + 1))?;
        }
        out.flush()?;
        written += 1;
    }
    ctx.check()?;
    Ok(Outcome {
        outputs: vec![folder.commit()?],
        note: Some(if written == 1 { "1 file unpacked".into() } else { format!("{written} files unpacked") }),
        ..Default::default()
    })
}

// ---------- What takes space ----------

pub fn space(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    if !input.is_dir() {
        return fail("That is not a folder.");
    }
    ctx.tick(0.05, "Looking inside")?;
    let (files, complete) = walk(input, ctx, None)?;
    // Add up by the first step under the folder.
    let mut by_child: HashMap<PathBuf, (u64, bool)> = HashMap::new();
    let mut total = 0u64;
    for f in &files {
        let rel = f.path.strip_prefix(input).unwrap_or(&f.path);
        let mut parts = rel.components();
        let Some(first) = parts.next() else { continue };
        let is_dir = parts.next().is_some();
        let e = by_child.entry(input.join(first)).or_insert((0, is_dir));
        e.0 += f.size;
        total += f.size;
    }
    if files.is_empty() {
        return fail("This folder is empty.");
    }
    let mut children: Vec<(PathBuf, u64, bool)> = by_child.into_iter().map(|(p, (s, d))| (p, s, d)).collect();
    children.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    const SHOWN: usize = 7;
    let biggest = children.first().map(|c| c.1).unwrap_or(1).max(1);
    let percent = |s: u64| if total == 0 { 0 } else { (s as f64 * 100.0 / total as f64).round() as u64 };
    let mut rows: Vec<Row> = children
        .iter()
        .take(SHOWN)
        .map(|(p, s, is_dir)| Row {
            label: if *is_dir { format!("{}/", file_name(p)) } else { file_name(p) },
            detail: format!("{}, {}%", human_size(*s), percent(*s)),
            path: Some(p.display().to_string()),
            fraction: Some(*s as f32 / biggest as f32),
            color: None,
            copy: None,
        })
        .collect();
    if children.len() > SHOWN {
        let rest: u64 = children[SHOWN..].iter().map(|c| c.1).sum();
        rows.push(Row {
            label: format!("{} more", children.len() - SHOWN),
            detail: format!("{}, {}%", human_size(rest), percent(rest)),
            path: None,
            fraction: Some(rest as f32 / biggest as f32),
            color: None,
            copy: None,
        });
    }
    let mut footer = format!("{} in {} files", human_size(total), files.len());
    if !complete {
        footer.push_str(". There is more; I stopped counting");
    }
    Ok(Outcome { report: Some(Report { title: format!("What takes space in {}", file_name(input)), rows, footer }), ..Default::default() })
}

// ---------- Duplicates ----------

/// Hash of the first 64 KB: a cheap way to tell most different files of the same size apart.
fn head_hash(path: &Path) -> Option<[u8; 32]> {
    use sha2::Digest;
    let mut buf = vec![0u8; 64 * 1024];
    let mut file = std::fs::File::open(path).ok()?;
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(_) => return None,
        }
    }
    Some(sha2::Sha256::digest(&buf[..filled]).into())
}

/// Groups of files with exactly the same content, biggest waste first.
pub fn duplicate_groups(root: &Path, ctx: &Ctx) -> Res<(Vec<Vec<PathBuf>>, usize, bool)> {
    ctx.tick(0.02, "Looking inside")?;
    let (files, complete) = walk(root, ctx, None)?;
    let count = files.len();
    // Same size first: a file with a size of its own cannot have a copy.
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    for f in files {
        if f.size > 0 {
            by_size.entry(f.size).or_default().push(f.path);
        }
    }
    let candidates: Vec<(u64, Vec<PathBuf>)> = by_size.into_iter().filter(|(_, v)| v.len() > 1).collect();
    let to_read: u64 = candidates.iter().map(|(s, v)| s * v.len() as u64).sum::<u64>().max(1);
    let mut read = 0u64;
    let mut groups: Vec<(u64, Vec<PathBuf>)> = Vec::new();
    for (size, paths) in candidates {
        let mut by_head: HashMap<[u8; 32], Vec<PathBuf>> = HashMap::new();
        for p in paths {
            ctx.check()?;
            match head_hash(&p) {
                Some(h) => by_head.entry(h).or_default().push(p),
                None => read += size,
            }
        }
        for (_, same_head) in by_head {
            if same_head.len() < 2 {
                read += size * same_head.len() as u64;
                continue;
            }
            let mut by_full: HashMap<String, Vec<PathBuf>> = HashMap::new();
            for p in same_head {
                let base = read;
                let mut local = 0u64;
                let digest = if size <= 64 * 1024 {
                    // The head hash already covered the whole file.
                    head_hash(&p).map(|h| h.iter().map(|b| format!("{b:02x}")).collect::<String>())
                } else {
                    hash::sha256(&p, |n| {
                        local += n;
                        ctx.tick(0.05 + 0.95 * (base + local) as f32 / to_read as f32, "Comparing files")
                    })
                    .map(Some)
                    .or_else(|e| if e == Fail::Cancelled { Err(e) } else { Ok(None) })?
                };
                read += size;
                if let Some(d) = digest {
                    by_full.entry(d).or_default().push(p);
                }
            }
            for (_, mut same) in by_full {
                if same.len() > 1 {
                    same.sort();
                    groups.push((size, same));
                }
            }
        }
    }
    groups.sort_by(|a, b| (b.0 * (b.1.len() as u64 - 1)).cmp(&(a.0 * (a.1.len() as u64 - 1))).then_with(|| a.1[0].cmp(&b.1[0])));
    Ok((groups.into_iter().map(|g| g.1).collect(), count, complete))
}

pub fn duplicates(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    if !input.is_dir() {
        return fail("That is not a folder.");
    }
    let (groups, count, complete) = duplicate_groups(input, ctx)?;
    let size_of = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let wasted: u64 = groups.iter().map(|g| size_of(&g[0]) * (g.len() as u64 - 1)).sum();
    let title = format!("Duplicates in {}", file_name(input));
    if groups.is_empty() {
        let footer = if count == 0 { "This folder is empty".to_string() } else { format!("No two files are the same. I looked at {count}") };
        return Ok(Outcome { report: Some(Report { title, rows: Vec::new(), footer }), ..Default::default() });
    }
    const SHOWN: usize = 8;
    let biggest = groups.first().map(|g| size_of(&g[0]) * (g.len() as u64 - 1)).unwrap_or(1).max(1);
    let rows: Vec<Row> = groups
        .iter()
        .take(SHOWN)
        .map(|g| {
            let waste = size_of(&g[0]) * (g.len() as u64 - 1);
            Row {
                label: file_name(&g[0]),
                detail: format!("{} copies, {} wasted", g.len(), human_size(waste)),
                path: Some(g[1].display().to_string()),
                fraction: Some(waste as f32 / biggest as f32),
                color: None,
                copy: None,
            }
        })
        .collect();
    let mut footer = format!("{} could be freed. ", human_size(wasted));
    footer.push_str(&if groups.len() == 1 { "1 file has copies".to_string() } else { format!("{} files have copies", groups.len()) });
    if !complete {
        footer.push_str(". There is more; I stopped counting");
    }
    // The whole list goes on the clipboard too, one group per block.
    let text = groups.iter().map(|g| g.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n")).collect::<Vec<_>>().join("\n\n");
    Ok(Outcome { report: Some(Report { title, rows, footer }), text: Some(text), ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    use serde_json::json;

    fn tree(dir: &TempDir) -> PathBuf {
        let root = dir.path("project");
        std::fs::create_dir_all(root.join("docs/deep")).unwrap();
        std::fs::create_dir_all(root.join("empty")).unwrap();
        std::fs::write(root.join("readme.txt"), "hello ".repeat(2000)).unwrap();
        std::fs::write(root.join("docs/a.txt"), "aaaa".repeat(50_000)).unwrap();
        std::fs::write(root.join("docs/deep/copy of a.txt"), "aaaa".repeat(50_000)).unwrap();
        std::fs::write(root.join("docs/b.txt"), "bbbb".repeat(50_000)).unwrap();
        std::fs::write(root.join("docs/deep/tiny.txt"), "x").unwrap();
        std::fs::write(root.join("tiny copy.txt"), "x").unwrap();
        std::fs::write(root.join("zero.bin"), "").unwrap();
        std::fs::write(root.join("zero too.bin"), "").unwrap();
        root
    }

    fn listing(root: &Path) -> Vec<(String, u64)> {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let progress = |_: f32, _: &str| {};
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        let mut v: Vec<(String, u64)> = walk(root, &ctx, None).unwrap().0.into_iter().map(|e| (zip_name(root, &e.path), e.size)).collect();
        v.sort();
        v
    }

    #[test]
    fn zip_then_unzip_gives_the_same_tree() {
        let dir = TempDir::new("zip");
        let root = tree(&dir);
        let zipped = run_now("folder.zip", &[root.clone()], json!({})).unwrap();
        let zip_path = &zipped.outputs[0];
        assert_eq!(zip_path.file_name().unwrap(), "project.zip");
        assert_eq!(zipped.note.as_deref(), Some("8 files inside"));
        assert!(zipped.saved.unwrap().1 < zipped.saved.unwrap().0);

        let out = run_now("zip.unzip", &[zip_path.clone()], json!({})).unwrap();
        let unpacked = &out.outputs[0];
        // "project" is taken by the original folder, so the new one gets a number.
        assert_eq!(unpacked.file_name().unwrap(), "project-1");
        assert_eq!(listing(&unpacked.join("project")), listing(&root));
        assert!(unpacked.join("project/empty").is_dir(), "empty folders survive");
        assert_eq!(std::fs::read(unpacked.join("project/docs/b.txt")).unwrap(), std::fs::read(root.join("docs/b.txt")).unwrap());
    }

    #[test]
    fn zip_of_loose_files() {
        let dir = TempDir::new("zip-files");
        let (a, b) = (dir.path("a.txt"), dir.path("b.jpg"));
        std::fs::write(&a, "a".repeat(10_000)).unwrap();
        std::fs::write(&b, [7u8; 500]).unwrap();
        let out = run_now("any.zip", &[a, b], json!({})).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "a.zip");
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&out.outputs[0]).unwrap()).unwrap();
        let names: Vec<String> = (0..archive.len()).map(|i| archive.by_index(i).unwrap().name().unwrap().to_string()).collect();
        assert_eq!(names, ["a.txt", "b.jpg"]);
        assert_eq!(archive.by_index(1).unwrap().compression(), zip::CompressionMethod::Stored);
    }

    #[test]
    fn unzip_stays_inside_its_folder() {
        let dir = TempDir::new("zip-slip");
        let evil = dir.path("evil.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&evil).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("../../escaped.txt", o).unwrap();
            w.write_all(b"out").unwrap();
            w.start_file("ok/inside.txt", o).unwrap();
            w.write_all(b"in").unwrap();
            w.finish().unwrap();
        }
        let out = run_now("zip.unzip", &[evil], json!({})).unwrap();
        assert!(out.outputs[0].join("ok/inside.txt").is_file());
        assert!(!dir.0.parent().unwrap().join("escaped.txt").exists());
        assert!(!dir.path("escaped.txt").exists());
        assert_eq!(out.note.as_deref(), Some("1 file unpacked"));

        let junk = dir.path("junk.zip");
        std::fs::write(&junk, b"PK\x03\x04 this is not a zip").unwrap();
        assert!(run_now("zip.unzip", &[junk], json!({})).is_err());
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 3, "a failed unzip leaves no folder");
    }

    #[test]
    fn space_lists_the_biggest_first() {
        let dir = TempDir::new("space");
        let root = tree(&dir);
        let report = run_now("folder.space", &[root.clone()], json!({})).unwrap().report.unwrap();
        assert_eq!(report.title, "What takes space in project");
        assert_eq!(report.rows[0].label, "docs/");
        assert_eq!(report.rows[0].fraction, Some(1.0));
        assert!(report.rows[0].detail.starts_with("586 KB, 98%"), "{}", report.rows[0].detail);
        assert_eq!(report.rows[1].label, "readme.txt");
        assert_eq!(report.rows[0].path.as_deref(), Some(root.join("docs").display().to_string().as_str()));
        assert!(report.footer.ends_with("in 8 files"), "{}", report.footer);
        let empty = dir.path("nothing");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(run_now("folder.space", &[empty], json!({})).is_err());
    }

    #[test]
    fn duplicates_are_found_by_content() {
        let dir = TempDir::new("dupes");
        let root = tree(&dir);
        let before = listing(&root);
        let out = run_now("folder.dupes", &[root.clone()], json!({})).unwrap();
        let report = out.report.unwrap();
        // The two big "aaaa" files and the two one byte files. Empty files do not count.
        assert_eq!(report.rows.len(), 2);
        assert_eq!(report.rows[0].label, "a.txt");
        assert_eq!(report.rows[0].detail, "2 copies, 195 KB wasted");
        assert_eq!(report.rows[1].detail, "2 copies, 1 bytes wasted");
        assert!(report.footer.contains("2 files have copies"));
        let text = out.text.unwrap();
        assert!(text.contains("copy of a.txt") && text.contains("tiny copy.txt") && !text.contains("b.txt"));
        assert_eq!(listing(&root), before, "nothing was removed or changed");

        let lonely = dir.path("lonely");
        std::fs::create_dir_all(&lonely).unwrap();
        std::fs::write(lonely.join("one.txt"), "1").unwrap();
        let report = run_now("folder.dupes", &[lonely], json!({})).unwrap().report.unwrap();
        assert!(report.rows.is_empty());
        assert_eq!(report.footer, "No two files are the same. I looked at 1");
    }
}
