//! Output names that never overwrite anything: `name.pdf`, then `name-1.pdf`, `name-2.pdf`.
//!
//! Outputs are written under a temporary name first and renamed when they are complete, so a
//! cancelled or failed job leaves nothing behind.

use super::{Fail, Res};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

static SERIAL: AtomicU32 = AtomicU32::new(0);

/// File name without its extension.
pub fn stem(path: &Path) -> String {
    let s = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if s.is_empty() { "file".into() } else { s }
}

/// A path in `dir` that does not exist yet. `ext` has no dot; empty for folders.
pub fn unique(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let name = |n: u32| {
        let base = if n == 0 { stem.to_string() } else { format!("{stem}-{n}") };
        if ext.is_empty() { base } else { format!("{base}.{ext}") }
    };
    (0..u32::MAX).map(|n| dir.join(name(n))).find(|p| !p.exists()).unwrap_or_else(|| dir.join(name(0)))
}

/// An output being written. It gets its real name on `commit`; dropped early, it is removed.
pub struct Pending {
    tmp: PathBuf,
    dest: PathBuf,
    done: bool,
}

impl Pending {
    /// Start an output file that will be called `stem.ext` (or `stem-1.ext`, and so on) in `dir`.
    pub fn file(dir: &Path, stem: &str, ext: &str) -> Res<Self> {
        Self::new(dir, stem, ext, false)
    }

    /// Start an output folder.
    pub fn dir(dir: &Path, name: &str) -> Res<Self> {
        Self::new(dir, name, "", true)
    }

    fn new(dir: &Path, stem: &str, ext: &str, is_dir: bool) -> Res<Self> {
        if !dir.is_dir() {
            return Err(Fail::Msg("The folder to save in is not there.".into()));
        }
        let n = SERIAL.fetch_add(1, Ordering::SeqCst);
        let tmp = dir.join(format!(".hatchling-{}-{n}.part", std::process::id()));
        if is_dir {
            std::fs::create_dir(&tmp)?;
        } else {
            std::fs::File::create(&tmp)?;
        }
        Ok(Self { tmp, dest: unique(dir, &clean(stem), ext), done: false })
    }

    /// Where to write for now.
    pub fn path(&self) -> &Path {
        &self.tmp
    }

    /// Give the output its real name. Returns the final path.
    pub fn commit(mut self) -> Res<PathBuf> {
        // Someone may have taken the name while we worked: look again.
        if self.dest.exists() {
            let dir = self.dest.parent().unwrap_or(Path::new(".")).to_path_buf();
            let ext = self.dest.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
            self.dest = unique(&dir, &stem(&self.dest), &ext);
        }
        std::fs::rename(&self.tmp, &self.dest)?;
        self.done = true;
        Ok(self.dest.clone())
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.done {
            if self.tmp.is_dir() {
                let _ = std::fs::remove_dir_all(&self.tmp);
            } else {
                let _ = std::fs::remove_file(&self.tmp);
            }
        }
    }
}

/// Characters Windows does not allow in names, and trailing dots or spaces.
fn clean(name: &str) -> String {
    let s: String = name.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c }).collect();
    let s = s.trim_end_matches(['.', ' ']).trim_start();
    if s.is_empty() { "file".into() } else { s.to_string() }
}

/// Write `bytes` as a new file called `stem.ext` in `dir`, never overwriting.
pub fn write_new(dir: &Path, stem: &str, ext: &str, bytes: &[u8]) -> Res<PathBuf> {
    let pending = Pending::file(dir, stem, ext)?;
    std::fs::write(pending.path(), bytes)?;
    pending.commit()
}

#[cfg(test)]
mod tests {
    use super::super::testing::TempDir;
    use super::*;

    #[test]
    fn never_overwrites() {
        let dir = TempDir::new("naming");
        let a = write_new(&dir.0, "report", "pdf", b"one").unwrap();
        let b = write_new(&dir.0, "report", "pdf", b"two").unwrap();
        let c = write_new(&dir.0, "report", "pdf", b"three").unwrap();
        assert_eq!(a.file_name().unwrap(), "report.pdf");
        assert_eq!(b.file_name().unwrap(), "report-1.pdf");
        assert_eq!(c.file_name().unwrap(), "report-2.pdf");
        assert_eq!(std::fs::read(&a).unwrap(), b"one");
        assert_eq!(std::fs::read(&b).unwrap(), b"two");
    }

    #[test]
    fn dropped_output_leaves_nothing() {
        let dir = TempDir::new("naming-drop");
        {
            let p = Pending::file(&dir.0, "x", "bin").unwrap();
            std::fs::write(p.path(), b"half").unwrap();
            let d = Pending::dir(&dir.0, "pages").unwrap();
            std::fs::write(d.path().join("a.txt"), b"a").unwrap();
        }
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
    }

    #[test]
    fn folders_and_odd_names() {
        let dir = TempDir::new("naming-dir");
        let d1 = Pending::dir(&dir.0, "photos").unwrap().commit().unwrap();
        let d2 = Pending::dir(&dir.0, "photos").unwrap().commit().unwrap();
        assert!(d1.is_dir() && d2.is_dir());
        assert_eq!(d2.file_name().unwrap(), "photos-1");
        let odd = write_new(&dir.0, "a:b?c. ", "txt", b"x").unwrap();
        assert_eq!(odd.file_name().unwrap(), "a_b_c.txt");
        assert_eq!(stem(Path::new("C:/x/holiday.final.JPG")), "holiday.final");
    }

    #[test]
    fn missing_folder_fails_plainly() {
        let dir = TempDir::new("naming-missing");
        assert!(Pending::file(&dir.path("nope"), "x", "txt").is_err());
    }
}
