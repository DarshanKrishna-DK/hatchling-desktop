//! A by-hand check of every picture, sound and video format against real files made by another
//! tool. Run with the folder of samples:
//!
//! `FEED_FIXTURES=C:\path\to\samples cargo test --lib feed::formats_check -- --ignored --nocapture`
//!
//! It copies the samples to a temporary folder, so the folder given is never written to.

use super::testing::*;
use super::{Kind, inspect};
use serde_json::json;
use std::path::PathBuf;

fn samples(exts: &[&str]) -> (TempDir, Vec<PathBuf>) {
    let src = PathBuf::from(std::env::var("FEED_FIXTURES").expect("set FEED_FIXTURES"));
    let dir = TempDir::new("formats");
    let mut out = Vec::new();
    for e in std::fs::read_dir(&src).unwrap().flatten() {
        let p = e.path();
        let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
        if exts.contains(&ext.as_str()) {
            let to = dir.path(&p.file_name().unwrap().to_string_lossy());
            std::fs::copy(&p, &to).unwrap();
            out.push(to);
        }
    }
    out.sort();
    (dir, out)
}

fn name(p: &PathBuf) -> String {
    p.file_name().unwrap().to_string_lossy().into_owned()
}

#[test]
#[ignore]
fn pictures_in_every_format_convert_to_every_format() {
    let (dir, mut files) = samples(&["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "ico", "avif", "heic", "heif"]);
    let svg = dir.path("drawing.svg");
    std::fs::write(&svg, r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="40"><rect width="64" height="40" fill="#ff5a3c"/><circle cx="32" cy="20" r="12" fill="#fff"/></svg>"##).unwrap();
    files.push(svg);
    let mut fails = 0;
    for f in &files {
        let kind = inspect(std::slice::from_ref(f)).items[0].kind;
        let mut row = format!("{:<14} {:?}:", name(f), kind);
        for to in ["png", "jpg", "webp", "avif", "gif", "bmp", "tiff", "ico"] {
            match run_now("img.convert", std::slice::from_ref(f), json!({ "format": to })) {
                Ok(o) => {
                    let back = super::images::dimensions(&o.outputs[0]);
                    row.push_str(&format!(" {to}={}", back.map(|(w, h)| format!("{w}x{h}")).unwrap_or("?".into())));
                    std::fs::remove_file(&o.outputs[0]).ok();
                }
                Err(e) => {
                    fails += 1;
                    row.push_str(&format!(" {to}=FAIL({e:?})"));
                }
            }
        }
        match run_now("img.pdf", std::slice::from_ref(f), json!({})) {
            Ok(o) => row.push_str(&format!(" pdf={}", o.note.unwrap_or_default())),
            Err(e) => {
                fails += 1;
                row.push_str(&format!(" pdf=FAIL({e:?})"));
            }
        }
        println!("{row}");
        assert!(matches!(kind, Kind::Image | Kind::Svg), "{} is {kind:?}", name(f));
    }
    assert_eq!(fails, 0);
}

#[test]
#[ignore]
fn sounds_in_every_format_convert_to_every_format() {
    let (_dir, files) = samples(&["mp3", "m4a", "aac", "wav", "flac", "ogg", "opus", "wma"]);
    let mut fails = 0;
    for f in &files {
        let ins = inspect(std::slice::from_ref(f));
        let mut row = format!("{:<12} {:?} [{}]:", name(f), ins.items[0].kind, ins.actions.iter().take(3).map(|a| a.id).collect::<Vec<_>>().join(" "));
        for to in ["mp3", "m4a", "wav", "flac"] {
            match run_now("aud.convert", std::slice::from_ref(f), json!({ "format": to })) {
                Ok(o) => {
                    let len = std::fs::metadata(&o.outputs[0]).map(|m| m.len()).unwrap_or(0);
                    row.push_str(&format!(" {to}={}KB", len / 1024));
                    std::fs::remove_file(&o.outputs[0]).ok();
                }
                Err(e) => {
                    fails += 1;
                    row.push_str(&format!(" {to}=FAIL({e:?})"));
                }
            }
        }
        println!("{row}");
    }
    assert_eq!(fails, 0);
}

#[test]
#[ignore]
fn videos_in_every_format_become_mp4_gif_and_sound() {
    let (_dir, files) = samples(&["mp4", "mov", "m4v", "avi", "mkv", "webm", "wmv"]);
    let mut fails = 0;
    for f in &files {
        let ins = inspect(std::slice::from_ref(f));
        let mut row = format!("{:<10} {:?}:", name(f), ins.items[0].kind);
        for (action, options) in [("vid.mp4", json!({})), ("vid.gif", json!({ "size": "5" })), ("vid.audio", json!({ "format": "mp3" }))] {
            match run_now(action, std::slice::from_ref(f), options) {
                Ok(o) => {
                    let len = std::fs::metadata(&o.outputs[0]).map(|m| m.len()).unwrap_or(0);
                    row.push_str(&format!(" {action}={}KB", len / 1024));
                    std::fs::remove_file(&o.outputs[0]).ok();
                }
                Err(e) => {
                    fails += 1;
                    row.push_str(&format!(" {action}=FAIL({e:?})"));
                }
            }
        }
        println!("{row}");
    }
    assert_eq!(fails, 0);
}

#[test]
#[ignore]
fn tables_documents_and_archives_convert_where_it_makes_sense() {
    let dir = TempDir::new("formats-data");
    let write = |name: &str, body: &str| {
        let p = dir.path(name);
        std::fs::write(&p, body).unwrap();
        p
    };
    let files = vec![
        write("people.csv", "name,age\nAda,36\nAlan,41\n"),
        write("people.tsv", "name\tage\nAda\t36\nAlan\t41\n"),
        write("people.json", r#"[{"name":"Ada","age":36},{"name":"Alan","age":41}]"#),
        write("people.yaml", "- name: Ada\n  age: 36\n- name: Alan\n  age: 41\n"),
        write("people.xml", "<?xml version=\"1.0\"?>\n<people><person><name>Ada</name><age>36</age></person><person><name>Alan</name><age>41</age></person></people>\n"),
        write("note.txt", "A short note.\n\nIt has two paragraphs.\n"),
        write("note.md", "# A note\n\nSome **bold** words and a [link](https://example.com).\n"),
        write("page.html", "<!doctype html><html><head><title>Page</title></head><body><h1>Hello</h1><p>A <b>web</b> page.</p></body></html>\n"),
    ];
    let mut fails = 0;
    let mut xlsx = None;
    for f in &files {
        let ins = inspect(std::slice::from_ref(f));
        let mut row = format!("{:<12} {:?} [{}]:", name(f), ins.items[0].kind, ins.actions.iter().take(4).map(|a| a.id).collect::<Vec<_>>().join(" "));
        for a in ins.actions.iter().filter(|a| a.id == "data.convert" || a.id == "docs.convert" || a.id == "docs.pdf" || a.id == "md.pdf" || a.id == "md.html") {
            let choices: Vec<String> = match a.options.first() {
                Some(super::OptSpec::Choice { choices, .. }) => choices.iter().map(|c| c.value.to_string()).collect(),
                _ => vec![String::new()],
            };
            for to in choices {
                match run_now(a.id, std::slice::from_ref(f), json!({ "to": to })) {
                    Ok(o) => {
                        let out = &o.outputs[0];
                        row.push_str(&format!(" {}={}", if to.is_empty() { a.id.to_string() } else { to.clone() }, name(out)));
                        if to == "xlsx" && xlsx.is_none() {
                            xlsx = Some(out.clone());
                        }
                    }
                    Err(e) => {
                        fails += 1;
                        row.push_str(&format!(" {to}=FAIL({e:?})"));
                    }
                }
            }
        }
        println!("{row}");
    }
    // The workbook made above goes back the other way.
    let xlsx = xlsx.expect("a CSV became a workbook");
    let ins = inspect(std::slice::from_ref(&xlsx));
    println!("{:<12} {:?} [{}]", name(&xlsx), ins.items[0].kind, ins.actions.iter().map(|a| a.id).collect::<Vec<_>>().join(" "));
    let back = run_now("data.convert", std::slice::from_ref(&xlsx), json!({ "to": "csv" })).unwrap();
    println!("  xlsx to csv: {:?}", std::fs::read_to_string(&back.outputs[0]).unwrap());

    // Archives: pack a folder as .tar.gz, then open it again.
    let packed = run_now("any.targz", &files[..2], json!({})).unwrap();
    let ins = inspect(std::slice::from_ref(&packed.outputs[0]));
    println!("{:<12} {:?} [{}]", name(&packed.outputs[0]), ins.items[0].kind, ins.actions.iter().map(|a| a.id).collect::<Vec<_>>().join(" "));
    let opened = run_now("archive.open", std::slice::from_ref(&packed.outputs[0]), json!({})).unwrap();
    println!("  opened into {} ({})", name(&opened.outputs[0]), opened.note.unwrap_or_default());
    assert_eq!(fails, 0);
}
