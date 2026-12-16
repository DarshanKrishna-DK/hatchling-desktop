//! Checksums: a fingerprint of a file, to check a download or compare two files.

use super::{Ctx, Fail, Outcome, Res, fail, file_name};
use std::io::Read;
use std::path::{Path, PathBuf};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Hash a file in chunks, calling `step(bytes_read)` after each one.
fn hash_with<D: sha2::Digest>(path: &Path, mut step: impl FnMut(u64) -> Res<()>) -> Res<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = D::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        step(n as u64)?;
    }
    Ok(hex(&hasher.finalize()))
}

/// SHA-256 of a whole file, as lower case hex.
pub fn sha256(path: &Path, step: impl FnMut(u64) -> Res<()>) -> Res<String> {
    hash_with::<sha2::Sha256>(path, step)
}

pub fn checksum(inputs: &[PathBuf], algo: &str, ctx: &Ctx) -> Res<Outcome> {
    let name = match algo {
        "sha256" => "SHA-256",
        "sha1" => "SHA-1",
        "md5" => "MD5",
        _ => return fail("I know SHA-256, SHA-1 and MD5."),
    };
    if inputs.iter().any(|p| p.is_dir()) {
        return fail("A checksum is for files, not folders.");
    }
    let total: u64 = inputs.iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum::<u64>().max(1);
    let mut done = 0u64;
    let mut lines = Vec::new();
    for path in inputs {
        let step = |n: u64| -> Res<()> {
            done += n;
            ctx.tick(done as f32 / total as f32, "")
        };
        let digest = match algo {
            "sha1" => hash_with::<sha1::Sha1>(path, step),
            "md5" => hash_with::<md5::Md5>(path, step),
            _ => hash_with::<sha2::Sha256>(path, step),
        }
        .map_err(|e| match e {
            Fail::Msg(_) if !path.exists() => Fail::Msg("I cannot find that file any more.".into()),
            other => other,
        })?;
        lines.push((digest, file_name(path)));
    }
    let text = if lines.len() == 1 {
        lines[0].0.clone()
    } else {
        // The layout sha256sum and friends print and check.
        lines.iter().map(|(d, n)| format!("{d}  {n}")).collect::<Vec<_>>().join("\n")
    };
    Ok(Outcome { text: Some(text), note: Some(format!("{name} copied")), ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    use serde_json::json;

    #[test]
    fn known_answers() {
        let dir = TempDir::new("hash");
        let f = dir.path("abc.txt");
        std::fs::write(&f, "abc").unwrap();
        let get = |algo: &str| run_now("any.checksum", &[f.clone()], json!({ "algo": algo })).unwrap().text.unwrap();
        assert_eq!(get("sha256"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(get("sha1"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(get("md5"), "900150983cd24fb0d6963f7d28e17f72");
        assert!(run_now("any.checksum", &[f], json!({ "algo": "crc" })).is_err());
    }

    #[test]
    fn several_files_and_big_files() {
        let dir = TempDir::new("hash-many");
        let (a, b) = (dir.path("a.bin"), dir.path("empty.bin"));
        // Bigger than one read chunk.
        std::fs::write(&a, vec![b'a'; 2_500_000]).unwrap();
        std::fs::write(&b, b"").unwrap();
        let out = run_now("any.checksum", &[a.clone(), b], json!({})).unwrap();
        let text = out.text.unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with("  a.bin") && lines[0].len() == 64 + 2 + 5);
        assert_eq!(lines[1], "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  empty.bin");
        assert_eq!(out.note.as_deref(), Some("SHA-256 copied"));
        assert_eq!(sha256(&a, |_| Ok(())).unwrap(), &lines[0][..64]);
        assert!(run_now("any.checksum", &[dir.0.clone()], json!({})).is_err(), "folders are refused");
    }
}
