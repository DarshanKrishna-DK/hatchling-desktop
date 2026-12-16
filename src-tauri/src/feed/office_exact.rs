//! An exact copy of an office file as a PDF, made by Microsoft Office or LibreOffice when one
//! of them is on this computer. Nothing is uploaded: both run here, hidden.
//!
//! Microsoft Office (Windows): a hidden PowerShell asks Word, Excel or PowerPoint through COM
//! to save a PDF. The paths go in through environment variables, never into the script text.
//! The Office program is closed afterwards unless the person has their own files open in it.
//!
//! LibreOffice: `soffice --headless --convert-to pdf` with a private profile, so the person's
//! own LibreOffice settings are never touched. One conversion runs at a time.
//!
//! The file is copied into a private folder first, so the original is only ever read. The PDF
//! is written there too and moved into place at the end, so a failure leaves nothing behind.
//! A conversion that takes more than two minutes, or is cancelled, is stopped.

// The coordinator wires these into the actions list; until then only the tests reach them.
#![cfg_attr(not(test), allow(dead_code))]

use super::naming::{self, Pending};
use super::office::{Family, OfficeKind, pages_note, sniff_office};
use super::{Ctx, Fail, Outcome, Res, fail};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(120);
const OFFICE: &str = "Microsoft Office";
const LIBRE: &str = "LibreOffice";

static SERIAL: AtomicU32 = AtomicU32::new(0);
/// LibreOffice shares one private profile, so conversions take turns.
static LIBRE_LOCK: Mutex<()> = Mutex::new(());
/// Office conversions take turns too.
static OFFICE_LOCK: Mutex<()> = Mutex::new(());

// ---------- What is installed ----------

#[cfg(windows)]
fn registered(prog_id: &str) -> bool {
    use windows::Win32::System::Registry::{HKEY, HKEY_CLASSES_ROOT, KEY_READ, RegCloseKey, RegOpenKeyExW};
    let key = windows::core::HSTRING::from(format!("{prog_id}\\CLSID"));
    let mut handle = HKEY::default();
    // SAFETY: the key name lives for the call and the handle is closed when it was opened.
    unsafe {
        if RegOpenKeyExW(HKEY_CLASSES_ROOT, &key, None, KEY_READ, &mut handle).is_ok() {
            let _ = RegCloseKey(handle);
            return true;
        }
    }
    false
}

#[cfg(not(windows))]
fn registered(_prog_id: &str) -> bool {
    false
}

fn prog_id(family: Family) -> &'static str {
    match family {
        Family::Words => "Word.Application",
        Family::Tables => "Excel.Application",
        Family::Slides => "PowerPoint.Application",
    }
}

fn office_for(family: Family) -> bool {
    cfg!(windows) && registered(prog_id(family))
}

/// Where LibreOffice's converter is, when it is installed.
pub fn soffice_path() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
            if let Some(root) = std::env::var_os(var) {
                candidates.push(PathBuf::from(root).join("LibreOffice").join("program").join("soffice.exe"));
            }
        }
        candidates.push(PathBuf::from(r"C:\Program Files\LibreOffice\program\soffice.exe"));
        candidates.push(PathBuf::from(r"C:\Program Files (x86)\LibreOffice\program\soffice.exe"));
    } else if cfg!(target_os = "macos") {
        candidates.push(PathBuf::from("/Applications/LibreOffice.app/Contents/MacOS/soffice"));
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(PathBuf::from(home).join("Applications/LibreOffice.app/Contents/MacOS/soffice"));
        }
    } else {
        candidates.push(PathBuf::from("/usr/bin/soffice"));
        candidates.push(PathBuf::from("/usr/bin/libreoffice"));
        candidates.push(PathBuf::from("/usr/local/bin/soffice"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// "Microsoft Office" or "LibreOffice" when one of them can make exact PDFs here.
pub fn exact_available() -> Option<&'static str> {
    if [Family::Words, Family::Tables, Family::Slides].into_iter().any(office_for) {
        Some(OFFICE)
    } else if soffice_path().is_some() {
        Some(LIBRE)
    } else {
        None
    }
}

/// Which program would make the exact PDF of this kind of file, if any.
pub fn exact_available_for(kind: OfficeKind) -> Option<&'static str> {
    if office_for(kind.family()) {
        Some(OFFICE)
    } else if soffice_path().is_some() {
        Some(LIBRE)
    } else {
        None
    }
}

// ---------- Converting ----------

/// An exact PDF through Microsoft Office when it is there, otherwise LibreOffice.
pub fn exact_pdf(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    exact_pdf_with(input, "", ctx)
}

/// An exact PDF. `engine` is "office", "libreoffice", or empty to pick (Office first).
pub fn exact_pdf_with(input: &Path, engine: &str, ctx: &Ctx) -> Res<Outcome> {
    ctx.tick(0.0, "Opening the document")?;
    let Some(kind) = sniff_office(input) else {
        return fail("This does not look like a Word, PowerPoint or Excel file.");
    };
    let use_office = match engine {
        "office" => {
            if !office_for(kind.family()) {
                return fail(match kind.family() {
                    Family::Words => "Microsoft Word is not on this computer.",
                    Family::Tables => "Microsoft Excel is not on this computer.",
                    Family::Slides => "Microsoft PowerPoint is not on this computer.",
                });
            }
            true
        }
        "libreoffice" => {
            if soffice_path().is_none() {
                return fail("LibreOffice is not on this computer. It is free to install.");
            }
            false
        }
        _ => {
            if office_for(kind.family()) {
                true
            } else if soffice_path().is_some() {
                false
            } else {
                return fail(super::office::needs_exact_message(kind));
            }
        }
    };
    let work = Work::new()?;
    // Work on a copy, so the original is only read.
    let ext = input.extension().map(|e| e.to_string_lossy().to_lowercase()).filter(|e| !e.is_empty() && e.len() <= 5).unwrap_or_else(|| default_ext(kind).into());
    let copy = work.0.join(format!("document.{ext}"));
    std::fs::copy(input, &copy)?;
    ctx.tick(0.1, if use_office { "Asking Microsoft Office" } else { "Asking LibreOffice" })?;
    let made = if use_office { with_office(&copy, kind, &work, ctx)? } else { with_libre(&copy, &work, ctx)? };
    if std::fs::metadata(&made).map(|m| m.len() < 64).unwrap_or(true) {
        return fail("The PDF did not come out. The file may be damaged.");
    }
    ctx.tick(0.95, "Saving")?;
    let pending = Pending::file(&ctx.dir_for(input), &naming::stem(input), "pdf")?;
    std::fs::copy(&made, pending.path())?;
    let path = pending.commit()?;
    let note = super::pdf::page_count(&path).map(|n| pages_note(n as usize)).unwrap_or_else(|| "PDF saved".into());
    Ok(Outcome { outputs: vec![path], note: Some(note), ..Default::default() })
}

fn default_ext(kind: OfficeKind) -> &'static str {
    match kind {
        OfficeKind::Docx => "docx",
        OfficeKind::Pptx => "pptx",
        OfficeKind::Xlsx => "xlsx",
        OfficeKind::Odt => "odt",
        OfficeKind::Ods => "ods",
        OfficeKind::Odp => "odp",
        OfficeKind::Doc => "doc",
        OfficeKind::Xls => "xls",
        OfficeKind::Ppt => "ppt",
        OfficeKind::Rtf => "rtf",
    }
}

/// A private folder for one conversion, removed when done.
struct Work(PathBuf);

impl Work {
    fn new() -> Res<Self> {
        let n = SERIAL.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("hatchling-office-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        // Office may hold a file for a moment after it closes.
        for _ in 0..10 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// Stop a process and the processes it started.
fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        let _ = hidden(Command::new("taskkill").args(["/PID", &child.id().to_string(), "/T", "/F"])).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Wait for a child, looking for a cancel every 200 ms. Stops it on cancel or timeout.
fn wait(child: &mut Child, ctx: &Ctx, what: &str, on_stop: &dyn Fn()) -> Res<std::process::ExitStatus> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(_) => {
                kill_tree(child);
                on_stop();
                return fail(format!("{what} stopped answering."));
            }
        }
        if let Err(e) = ctx.check() {
            kill_tree(child);
            on_stop();
            return Err(e);
        }
        if start.elapsed() > TIMEOUT {
            kill_tree(child);
            on_stop();
            return fail(format!("{what} took more than two minutes, so I stopped it."));
        }
        let elapsed = start.elapsed().as_secs_f32();
        // Progress creeps on while waiting, so the ring does not look stuck.
        let _ = (ctx.progress)((0.15 + 0.75 * (1.0 - (-elapsed / 20.0).exp())).min(0.9), "Making the PDF");
        std::thread::sleep(Duration::from_millis(200));
    }
}

const OFFICE_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$code = 0
$in = $env:HATCHLING_IN
$out = $env:HATCHLING_OUT
$kind = $env:HATCHLING_KIND
function Save-Pid($name) {
  try {
    $p = Get-CimInstance Win32_Process -Filter ("Name='" + $name + "'") | Where-Object { $_.CommandLine -match 'Embedding' } | Sort-Object CreationDate -Descending | Select-Object -First 1
    if ($p) { Set-Content -LiteralPath $env:HATCHLING_PID -Value $p.ProcessId }
  } catch {}
}
# Office says it is busy when it is still starting or the computer is loaded: try again.
function Retry([scriptblock]$step) {
  for ($i = 0; ; $i++) {
    try { return & $step } catch {
      $h = $_.Exception.HResult
      if ($i -ge 20 -or -not ($h -eq -2147418111 -or $h -eq -2147417846 -or $_.Exception.Message -match 'busy|rejected')) { throw }
      Start-Sleep -Milliseconds 500
    }
  }
}
$app = $null
$file = $null
try {
  if ($kind -eq 'word') {
    $app = New-Object -ComObject Word.Application
    Save-Pid 'WINWORD.EXE'
    $app.Visible = $false
    $app.DisplayAlerts = 0
    $file = Retry { $app.Documents.Open($in, $false, $true, $false, 'hatchling-no-password') }
    Retry { $file.ExportAsFixedFormat($out, 17) }
  } elseif ($kind -eq 'excel') {
    $app = New-Object -ComObject Excel.Application
    Save-Pid 'EXCEL.EXE'
    $app.Visible = $false
    $app.DisplayAlerts = $false
    $app.AskToUpdateLinks = $false
    $file = Retry { $app.Workbooks.Open($in, 0, $true, 5, 'hatchling-no-password') }
    Retry { $file.ExportAsFixedFormat(0, $out) }
  } else {
    $app = New-Object -ComObject PowerPoint.Application
    Save-Pid 'POWERPNT.EXE'
    $file = Retry { $app.Presentations.Open($in, $true, $false, $false) }
    Retry { $file.SaveAs($out, 32) }
  }
} catch {
  [Console]::Error.WriteLine($_.Exception.Message)
  $code = 2
} finally {
  if ($file) {
    try {
      if ($kind -eq 'word') { $file.Saved = $true; $file.Close() }
      elseif ($kind -eq 'excel') { $file.Close($false) }
      else { $file.Close() }
    } catch {}
  }
  if ($app) {
    try {
      if ($kind -eq 'word') { $left = $app.Documents.Count }
      elseif ($kind -eq 'excel') { $left = $app.Workbooks.Count }
      else { $left = $app.Presentations.Count }
      if ($left -eq 0) { $app.Quit() }
    } catch {}
    try { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($app) } catch {}
  }
}
exit $code
"#;

const SWEEP_SCRIPT: &str = r#"
$since = (Get-Date).AddSeconds(-[double]$env:HATCHLING_AGE)
Get-CimInstance Win32_Process -Filter ("Name='" + $env:HATCHLING_EXE + "'") | Where-Object { $_.CommandLine -match 'Embedding' -and $_.CreationDate -ge $since } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
"#;

/// Wait for a turn at a lock, looking for a cancel now and then.
fn take_turn<'a>(lock: &'a Mutex<()>, ctx: &Ctx) -> Res<std::sync::MutexGuard<'a, ()>> {
    loop {
        match lock.try_lock() {
            Ok(g) => return Ok(g),
            Err(std::sync::TryLockError::Poisoned(p)) => return Ok(p.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {
                ctx.check()?;
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

fn encoded(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    super::images::base64(&bytes)
}

fn with_office(copy: &Path, kind: OfficeKind, work: &Work, ctx: &Ctx) -> Res<PathBuf> {
    if !cfg!(windows) {
        return fail("Microsoft Office can only be used on Windows here.");
    }
    let (app_kind, name) = match kind.family() {
        Family::Words => ("word", "Microsoft Word"),
        Family::Tables => ("excel", "Microsoft Excel"),
        Family::Slides => ("powerpoint", "Microsoft PowerPoint"),
    };
    let out = work.0.join("out.pdf");
    let pid_file = work.0.join("office.pid");
    let err_file = work.0.join("errors.txt");
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-EncodedCommand", &encoded(OFFICE_SCRIPT)])
        .env("HATCHLING_IN", copy)
        .env("HATCHLING_OUT", &out)
        .env("HATCHLING_KIND", app_kind)
        .env("HATCHLING_PID", &pid_file)
        .current_dir(&work.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&err_file).map(Stdio::from).unwrap_or_else(|_| Stdio::null()));
    // One Office conversion at a time, so a stopped one can be told apart from the others.
    let _turn = take_turn(&OFFICE_LOCK, ctx)?;
    let started = Instant::now();
    let mut child = hidden(&mut cmd).spawn().map_err(|_| Fail::Msg("I could not start PowerShell to ask Microsoft Office.".into()))?;
    // On cancel or timeout, the Office program this started is stopped too: by the number the
    // script wrote down, and, in case it had no time to, any Office started for automation
    // since this began. Programs the person opened themselves are never touched.
    let exe = match kind.family() {
        Family::Words => "WINWORD.EXE",
        Family::Tables => "EXCEL.EXE",
        Family::Slides => "POWERPNT.EXE",
    };
    let stop_office = || {
        if let Some(pid) = std::fs::read_to_string(&pid_file).ok().and_then(|s| s.trim().parse::<u32>().ok()) {
            let _ = hidden(Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"])).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
        // The program may still be starting up.
        std::thread::sleep(Duration::from_millis(1500));
        let age = started.elapsed().as_secs_f32() + 3.0;
        let mut sweep = Command::new("powershell.exe");
        sweep
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-EncodedCommand", &encoded(SWEEP_SCRIPT)])
            .env("HATCHLING_EXE", exe)
            .env("HATCHLING_AGE", format!("{age:.0}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = hidden(&mut sweep).status();
    };
    let status = wait(&mut child, ctx, name, &stop_office)?;
    if !status.success() || !out.is_file() {
        let detail = std::fs::read_to_string(&err_file).unwrap_or_default().to_lowercase();
        #[cfg(test)]
        eprintln!("{name} said: {}", detail.trim());
        if detail.contains("password") {
            return fail(super::office::LOCKED);
        }
        return fail(format!("{name} could not turn this file into a PDF."));
    }
    Ok(out)
}

/// A file address for LibreOffice's `-env:UserInstallation`.
fn file_url(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from(if s.starts_with('/') { "file://" } else { "file:///" });
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn with_libre(copy: &Path, work: &Work, ctx: &Ctx) -> Res<PathBuf> {
    let Some(soffice) = soffice_path() else {
        return fail("LibreOffice is not on this computer. It is free to install.");
    };
    // The console version waits for the work to finish and shows no window.
    let console = soffice.with_extension("com");
    let program = if cfg!(windows) && console.is_file() { console } else { soffice };
    let _turn = take_turn(&LIBRE_LOCK, ctx)?;
    let profile = std::env::temp_dir().join("hatchling-libreoffice-profile");
    let out_dir = work.0.join("out");
    std::fs::create_dir_all(&out_dir)?;
    let mut cmd = Command::new(&program);
    cmd.arg("--headless")
        .arg("--norestore")
        .arg("--nologo")
        .arg("--nodefault")
        .arg("--nolockcheck")
        .arg(format!("-env:UserInstallation={}", file_url(&profile)))
        .arg("--convert-to")
        .arg("pdf")
        .arg("--outdir")
        .arg(&out_dir)
        .arg(copy)
        .current_dir(&work.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = hidden(&mut cmd).spawn().map_err(|_| Fail::Msg("I could not start LibreOffice.".into()))?;
    let status = wait(&mut child, ctx, "LibreOffice", &|| {});
    let made = out_dir.join(format!("{}.pdf", naming::stem(copy)));
    match status {
        Ok(s) if made.is_file() => {
            let _ = s;
            Ok(made)
        }
        Ok(_) => {
            // A damaged profile is made again next time.
            let _ = std::fs::remove_dir_all(&profile);
            fail("LibreOffice could not turn this file into a PDF.")
        }
        Err(Fail::Cancelled) => Err(Fail::Cancelled),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&profile);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::office::fixtures;
    use super::super::office_docx::tests::{ctx_run, make_docx, para};
    use super::super::testing::TempDir;
    use super::*;

    #[test]
    fn addresses_for_libreoffice_are_escaped() {
        assert_eq!(file_url(Path::new(r"C:\Users\A B\Temp\p")), "file:///C:/Users/A%20B/Temp/p");
        assert_eq!(file_url(Path::new("/tmp/x y")), "file:///tmp/x%20y");
        assert!(!encoded("exit 0").is_empty());
    }

    #[test]
    fn not_an_office_file_fails_plainly() {
        let dir = TempDir::new("exact-bad");
        let p = dir.path("x.docx");
        std::fs::write(&p, b"hello").unwrap();
        assert!(matches!(ctx_run(|ctx| exact_pdf(&p, ctx)), Err(Fail::Msg(m)) if m.contains("does not look like")));
    }

    /// Runs the real programs: `cargo test --lib feed::office_exact -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn exact_copies_through_office_and_libreoffice() {
        let dir = TempDir::new("exact-real");
        let docx = dir.path("letter.docx");
        let body: String = (0..60).map(|i| para(&format!("Exact line {i}"))).collect();
        make_docx(&docx, &body, &[], "");
        let xlsx = dir.path("sums.xlsx");
        let mut book = rust_xlsxwriter::Workbook::new();
        let s = book.add_worksheet();
        s.write(0, 0, "Exact sheet").unwrap();
        s.write(1, 0, 42.0).unwrap();
        book.save(&xlsx).unwrap();
        let pptx = dir.path("deck.pptx");
        super::super::office_pptx::tests::make_pptx(&pptx, &["Exact slide one", "Exact slide two"], false);
        println!("exact_available: {:?}", exact_available());
        for engine in ["office", "libreoffice"] {
            for (file, word) in [(&docx, "Exact line 59"), (&xlsx, "Exact sheet"), (&pptx, "Exact slide two")] {
                let start = Instant::now();
                let r = ctx_run(|ctx| exact_pdf_with(file, engine, ctx));
                let took = start.elapsed().as_secs_f32();
                match r {
                    Ok(out) => {
                        let (text, pages, _) = fixtures::read_pdf(&out.outputs[0]);
                        println!("{engine} {}: {pages} pages in {took:.1} s, words found: {}", file.display(), text.contains(word));
                        assert!(text.contains(word), "{text}");
                    }
                    Err(e) => println!("{engine} {}: {e:?} after {took:.1} s", file.display()),
                }
            }
        }
        // Cancelled halfway, the program is stopped and nothing is saved.
        for engine in ["office", "libreoffice"] {
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let progress = |_: f32, _: &str| {};
            let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: Some(&dir.0) };
            let start = Instant::now();
            let r = std::thread::scope(|s| {
                s.spawn(|| {
                    std::thread::sleep(Duration::from_millis(if engine == "office" { 1200 } else { 800 }));
                    cancel.store(true, std::sync::atomic::Ordering::SeqCst);
                });
                exact_pdf_with(&docx, engine, &ctx)
            });
            println!("{engine} cancelled: {:?} after {:.1} s", r.as_ref().err(), start.elapsed().as_secs_f32());
            assert_eq!(r.unwrap_err(), Fail::Cancelled);
        }
        // Nothing is left in the private folders.
        let left: Vec<_> = std::fs::read_dir(std::env::temp_dir()).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().starts_with(&format!("hatchling-office-{}-", std::process::id()))).collect();
        assert!(left.is_empty(), "{left:?}");
    }
}
