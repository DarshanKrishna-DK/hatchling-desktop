//! The parts of Feed me that lean on the operating system instead of bundling big libraries:
//! reading text in pictures (OCR), drawing PDF pages, lowering worker priority, reading the
//! selection in the file manager and the Send to entry.
//!
//! Windows: Windows.Media.Ocr, Windows.Data.Pdf, the shell's COM interfaces.
//! macOS: see `native_mac.rs` (Vision and PDFKit through the system's script host).
//! Everything runs on this computer.

use super::naming::{self, Pending};
use super::{Ctx, Fail, Outcome, Res, fail};
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
#[path = "native_mac.rs"]
mod mac;

/// COM on the calling thread for as long as this is held (Windows): started on creation and
/// ended on drop when the start counted, so every start has its end on the same thread. Hold
/// it before any COM or WinRT object of the work, so those are released first.
#[cfg(windows)]
pub struct ComScope(bool);

#[cfg(windows)]
impl ComScope {
    /// The shared (multithreaded) apartment, which WinRT and Media Foundation work in.
    pub fn shared() -> Self {
        // SAFETY: plain COM start; S_OK and S_FALSE both count and are paired on drop.
        Self(unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) }.is_ok())
    }

    /// A single threaded apartment, which the shell's objects want.
    pub fn single() -> Self {
        // SAFETY: as above.
        Self(unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

#[cfg(windows)]
impl Drop for ComScope {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: pairs with the start that counted, on the same thread.
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

/// Lower the calling thread's priority so jobs never fight the mascot or the user's apps.
pub fn lower_thread_priority() {
    #[cfg(windows)]
    // SAFETY: the pseudo handle of the current thread is always valid.
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
        }
        // QOS_CLASS_UTILITY: long running work the user is not waiting on with held breath.
        // SAFETY: plain C call on the current thread.
        unsafe {
            pthread_set_qos_class_self_np(0x11, 0);
        }
    }
}

/// Per thread setup for workers (COM on Windows).
pub fn init_worker_thread() {
    #[cfg(windows)]
    // SAFETY: WinRT and COM for this thread; workers live as long as the app.
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
}

/// Can this computer read the words in a picture? Windows only for now: the macOS side
/// (Vision) is still a stub, so on a Mac the actions that need it are not offered at all.
pub fn can_ocr() -> bool {
    cfg!(windows)
}

/// Can this computer draw PDF pages? Windows only for now, as `can_ocr` (PDFKit on a Mac is
/// still a stub).
pub fn can_render_pdf() -> bool {
    cfg!(windows)
}

const NO_OCR: &str = "Reading text in pictures is not available on this computer.";

/// Read the words in a picture.
pub fn ocr(img: &image::DynamicImage) -> Res<String> {
    #[cfg(windows)]
    {
        win::ocr(img)
    }
    #[cfg(target_os = "macos")]
    {
        mac::ocr(img)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = img;
        fail(NO_OCR)
    }
}

/// Draw each page of a PDF about `dpi` dots per inch and hand it to `each(index, count, page)`.
pub fn render_pdf(path: &Path, dpi: f32, each: &mut dyn FnMut(u32, u32, image::DynamicImage) -> Res<()>) -> Res<u32> {
    #[cfg(windows)]
    {
        win::render_pdf(path, dpi, None, each)
    }
    #[cfg(target_os = "macos")]
    {
        mac::render_pdf(path, dpi, None, each)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (path, dpi, each);
        fail("Drawing PDF pages is not available on this computer.")
    }
}

/// A small picture of the first page of a PDF, as a data URL.
pub fn pdf_thumb(path: &Path, max: u32) -> Option<String> {
    if !path.extension().map(|e| e.eq_ignore_ascii_case("pdf")).unwrap_or(false) {
        return None;
    }
    let mut first = None;
    let mut keep = |_: u32, _: u32, img: image::DynamicImage| -> Res<()> {
        first = Some(img);
        Ok(())
    };
    #[cfg(windows)]
    let _ = win::render_pdf(path, 30.0, Some(1), &mut keep);
    #[cfg(target_os = "macos")]
    let _ = mac::render_pdf(path, 30.0, Some(1), &mut keep);
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = &mut keep;
    super::images::thumb_of(&first?, max)
}

// ---------- Actions built on the above ----------

pub fn pdf_to_images(input: &Path, format: &str, ctx: &Ctx) -> Res<Outcome> {
    super::check_size(input)?;
    let jpg = format == "jpg";
    let stem = naming::stem(input);
    let folder = Pending::dir(&ctx.dir_for(input), &format!("{stem}-pictures"))?;
    let root = folder.path().to_path_buf();
    let pages = render_pdf(input, 150.0, &mut |i, n, img| {
        ctx.tick(i as f32 / n as f32, &format!("Page {} of {n}", i + 1))?;
        let width = n.to_string().len().max(2);
        let name = format!("{stem}-{:0width$}.{}", i + 1, if jpg { "jpg" } else { "png" });
        if jpg {
            std::fs::write(root.join(name), super::images::encode_jpeg(&img, 88)?)?;
        } else {
            img.save_with_format(root.join(name), image::ImageFormat::Png).map_err(|_| Fail::Msg("I could not save a page as a picture.".into()))?;
        }
        Ok(())
    })?;
    ctx.check()?;
    Ok(Outcome { outputs: vec![folder.commit()?], note: Some(if pages == 1 { "1 page, one picture".into() } else { format!("{pages} pages, one picture each") }), ..Default::default() })
}

/// Read a scanned PDF: draw each page, then read the words in the drawing.
pub fn pdf_ocr(input: &Path, ctx: &Ctx) -> Res<String> {
    if !can_ocr() {
        return fail(NO_OCR);
    }
    let mut out = String::new();
    render_pdf(input, 200.0, &mut |i, n, img| {
        ctx.tick(i as f32 / n as f32, &format!("Reading page {} of {n}", i + 1))?;
        let text = ocr(&img)?;
        let text = text.trim();
        if !text.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(text);
        }
        Ok(())
    })?;
    Ok(out)
}

pub fn images_to_text(inputs: &[PathBuf], ctx: &Ctx) -> Res<Outcome> {
    if !can_ocr() {
        return fail(NO_OCR);
    }
    let mut out = String::new();
    for (i, path) in inputs.iter().enumerate() {
        ctx.tick(i as f32 / inputs.len() as f32, if inputs.len() > 1 { "Reading pictures" } else { "Reading" })?;
        let img = super::images::load(path)?;
        ctx.check()?;
        let text = ocr(&img)?;
        let text = text.trim();
        if !text.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(text);
        }
    }
    if out.is_empty() {
        return fail(if inputs.len() == 1 { "I could not find any words in this picture." } else { "I could not find any words in these pictures." });
    }
    let words = out.split_whitespace().count();
    Ok(Outcome { note: Some(if words == 1 { "1 word copied".into() } else { format!("{words} words copied") }), text: Some(out), ..Default::default() })
}

// ---------- File manager selection (for the global shortcut) ----------

/// The files selected in the file manager window in front (Explorer or Finder).
/// `Err` carries a plain message when the system would not say.
pub fn selected_files() -> Result<Vec<PathBuf>, String> {
    #[cfg(windows)]
    {
        Ok(win::explorer_selection())
    }
    #[cfg(target_os = "macos")]
    {
        mac::finder_selection()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Ok(Vec::new())
    }
}

/// True while something is being dragged with the mouse anywhere on screen (a file out of
/// Explorer, say). Windows only; elsewhere the mascot notices when the drag reaches it.
pub fn drag_in_progress() -> bool {
    #[cfg(windows)]
    {
        win::drag_in_progress()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Files on the clipboard (copied in the file manager), if any.
pub fn clipboard_files() -> Vec<PathBuf> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        arboard::Clipboard::new().ok().and_then(|mut c| c.get().file_list().ok()).unwrap_or_default()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Vec::new()
    }
}

/// The text on the clipboard, if there is any.
pub fn paste_text() -> Option<String> {
    if cfg!(test) {
        return None;
    }
    arboard::Clipboard::new().and_then(|mut c| c.get_text()).ok()
}

/// Put a picture on the clipboard. (Not in tests: they never touch the user's clipboard.)
pub fn copy_image(img: &image::RgbaImage) -> bool {
    if cfg!(test) {
        return false;
    }
    let data = arboard::ImageData { width: img.width() as usize, height: img.height() as usize, bytes: std::borrow::Cow::Borrowed(img.as_raw()) };
    arboard::Clipboard::new().and_then(|mut c| c.set_image(data)).is_ok()
}

/// Can this computer read the colour under the cursor (`cursor_dot`)? Windows only for now.
pub fn can_pick_colour() -> bool {
    cfg!(windows)
}

/// Where the cursor is (physical pixels) and the colour of the one dot of the screen under it.
pub fn cursor_dot() -> Option<((i32, i32), [u8; 3])> {
    #[cfg(windows)]
    // SAFETY: plain calls; the screen handle is given back before returning.
    unsafe {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut p = POINT::default();
        GetCursorPos(&mut p).ok()?;
        let dc = GetDC(None);
        if dc.is_invalid() {
            return None;
        }
        let c = GetPixel(dc, p.x, p.y).0;
        ReleaseDC(None, dc);
        if c == 0xFFFF_FFFF {
            return None;
        }
        Some(((p.x, p.y), [(c & 0xFF) as u8, ((c >> 8) & 0xFF) as u8, ((c >> 16) & 0xFF) as u8]))
    }
    #[cfg(not(windows))]
    None
}

pub fn copy_text(text: &str) -> bool {
    arboard::Clipboard::new().and_then(|mut c| c.set_text(text.to_string())).is_ok()
}

// ---------- Send to (Windows) ----------

pub fn send_to_supported() -> bool {
    cfg!(windows)
}

/// Whether "Send to > Hatchling" is installed.
pub fn send_to_installed() -> bool {
    #[cfg(windows)]
    {
        win::send_to_link().map(|p| p.exists()).unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Add or remove the "Send to > Hatchling" entry. Per user, no administrator rights needed.
pub fn set_send_to(on: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        win::set_send_to(on)
    }
    #[cfg(not(windows))]
    {
        let _ = on;
        Err("Send to is a Windows feature.".into())
    }
}

/// "Ctrl+Alt+H" as the word a Windows shortcut file stores: the key in the low byte and the
/// modifiers in the high one. `None` for keys a shortcut file cannot hold (the Windows key) or
/// that Explorer would not listen for (no Ctrl or Alt, unless it is a function key).
pub fn hotkey_word(keys: &str) -> Option<u16> {
    let (mut mods, mut key, mut function) = (0u16, None, false);
    for part in keys.split('+') {
        let part = part.trim().to_ascii_lowercase();
        match part.as_str() {
            "shift" => mods |= 0x01,
            "ctrl" | "control" => mods |= 0x02,
            "alt" | "option" => mods |= 0x04,
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => key = Some(k.as_bytes()[0].to_ascii_uppercase() as u16),
            k => {
                let n = k.strip_prefix('f')?.parse::<u16>().ok().filter(|n| (1..=24).contains(n))?;
                key = Some(0x70 + n - 1);
                function = true;
            }
        }
    }
    let key = key?;
    (function || mods & 0x06 != 0).then_some((mods << 8) | key)
}

/// True where the system can start the app with a key (the Start menu shortcut on Windows).
/// Never in debug builds, so a development copy does not write to the Start menu.
pub fn launch_key_supported() -> bool {
    cfg!(windows) && !cfg!(debug_assertions)
}

/// Give the Start menu shortcut this key, so Windows starts the app when it is pressed, or
/// take the key away with `None`.
pub fn set_launch_key(keys: Option<&str>) -> Result<(), String> {
    #[cfg(windows)]
    {
        let Some(link) = win::start_menu_link() else { return Err("I could not find the Start menu.".into()) };
        match keys {
            None if !link.exists() => Ok(()),
            None => win::set_link_hotkey(&link, None, 0),
            Some(keys) => {
                let word = hotkey_word(keys).ok_or("Windows cannot start an app with that key. Use Ctrl or Alt with a letter or a number.")?;
                let exe = std::env::current_exe().map_err(|_| "I could not find where the app is installed.")?;
                win::set_link_hotkey(&link, Some(&exe), word)
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = keys;
        Ok(())
    }
}

/// Windows gives the first window of an app started from a shortcut with a key that same key,
/// to bring the window to the front. The app listens for the key itself, so take it off.
pub fn forget_window_key(win: &tauri::WebviewWindow) {
    #[cfg(windows)]
    if let Ok(hwnd) = win.hwnd() {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_SETHOTKEY};
        // SAFETY: a plain message to a window of this process.
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_SETHOTKEY, WPARAM(0), LPARAM(0));
        }
    }
    #[cfg(not(windows))]
    let _ = win;
}

#[cfg(windows)]
pub use win::{Shape, set_window_shape};

#[cfg(windows)]
mod win {
    use super::*;
    use image::DynamicImage;
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::StorageFile;
    use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream};
    use windows::Win32::Foundation::{HWND, MAX_PATH};
    use windows::Win32::System::Com::{CLSCTX_ALL, CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile, IServiceProvider};
    use windows::Win32::UI::Shell::{
        FOLDERID_SendTo, IFolderView, IShellBrowser, IShellItemArray, IShellLinkW, IShellWindows, IWebBrowserApp, KF_FLAG_DEFAULT, SHGetKnownFolderPath, SIGDN_FILESYSPATH, SVGIO_SELECTION, SWC_DESKTOP,
        SWFO_NEEDDISPATCH, ShellLink, ShellWindows,
    };
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, GetClassNameW, GetForegroundWindow, IsWindowVisible};
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::{HSTRING, Interface, PCWSTR, w};

    fn os_fail(what: &'static str) -> impl Fn(windows::core::Error) -> Fail {
        move |_| Fail::Msg(what.into())
    }

    // ----- OCR -----

    pub fn ocr(img: &DynamicImage) -> Res<String> {
        let _com = super::ComScope::shared();
        let err = os_fail("I could not read the text in this picture.");
        let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_| Fail::Msg("Windows has no language pack for reading text. Add one in Settings, under Language.".into()))?;
        // Very large pictures are scaled down to what the reader accepts; small ones are
        // doubled, which helps it with small print.
        let max = OcrEngine::MaxImageDimension().unwrap_or(10_000).min(6000);
        let (w, h) = (img.width(), img.height());
        let long = w.max(h);
        let scaled;
        let img = if long > max {
            let s = max as f64 / long as f64;
            scaled = super::super::images::resize_to(img, (w as f64 * s) as u32, (h as f64 * s) as u32).ok_or(Fail::Msg("I could not read the text in this picture.".into()))?;
            &scaled
        } else if long < 1000 && long >= 16 {
            scaled = super::super::images::resize_to(img, w * 2, h * 2).ok_or(Fail::Msg("I could not read the text in this picture.".into()))?;
            &scaled
        } else {
            img
        };
        let (w, h) = (img.width(), img.height());
        let (rgb, gray) = super::super::images::flat_pixels(img);
        let bgra: Vec<u8> = if gray { rgb.iter().flat_map(|g| [*g, *g, *g, 255]).collect() } else { rgb.chunks_exact(3).flat_map(|p| [p[2], p[1], p[0], 255]).collect() };
        let writer = DataWriter::new().map_err(&err)?;
        writer.WriteBytes(&bgra).map_err(&err)?;
        let buffer = writer.DetachBuffer().map_err(&err)?;
        let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(&buffer, BitmapPixelFormat::Bgra8, w as i32, h as i32, BitmapAlphaMode::Premultiplied).map_err(&err)?;
        let result = engine.RecognizeAsync(&bitmap).and_then(|op| op.join()).map_err(&err)?;
        let mut out = String::new();
        for line in result.Lines().map_err(&err)? {
            if let Ok(text) = line.Text() {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&text.to_string_lossy());
            }
        }
        Ok(out)
    }

    // ----- PDF pages -----

    pub fn render_pdf(path: &Path, dpi: f32, limit: Option<u32>, each: &mut dyn FnMut(u32, u32, DynamicImage) -> Res<()>) -> Res<u32> {
        let _com = super::ComScope::shared();
        let err = os_fail("I could not draw this PDF.");
        let full = std::fs::canonicalize(path)?;
        // Windows wants a plain path here, without the \\?\ prefix canonicalize adds.
        let plain = full.display().to_string();
        let plain = plain.strip_prefix(r"\\?\").unwrap_or(&plain).to_string();
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(plain)).and_then(|op| op.join()).map_err(&err)?;
        let doc = PdfDocument::LoadFromFileAsync(&file).and_then(|op| op.join()).map_err(|e| {
            // 0x8007052B: the PDF needs a password.
            if e.code().0 as u32 == 0x8007_052B { Fail::Msg("This PDF is password protected.".into()) } else { Fail::Msg("I could not draw this PDF.".into()) }
        })?;
        let total = doc.PageCount().map_err(&err)?;
        let count = limit.map(|l| l.min(total)).unwrap_or(total);
        for i in 0..count {
            let page = doc.GetPage(i).map_err(&err)?;
            // Page sizes are in units of 1/96 inch.
            let size = page.Size().map_err(&err)?;
            let scale = (dpi / 96.0).min(8000.0 / size.Width.max(size.Height).max(1.0));
            let options = PdfPageRenderOptions::new().map_err(&err)?;
            options.SetDestinationWidth((size.Width * scale).round().max(1.0) as u32).map_err(&err)?;
            options.SetDestinationHeight((size.Height * scale).round().max(1.0) as u32).map_err(&err)?;
            let stream = InMemoryRandomAccessStream::new().map_err(&err)?;
            page.RenderWithOptionsToStreamAsync(&stream, &options).and_then(|op| op.join()).map_err(&err)?;
            let len = stream.Size().map_err(&err)? as u32;
            let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).map_err(&err)?).map_err(&err)?;
            reader.LoadAsync(len).and_then(|op| op.join()).map_err(&err)?;
            let mut png = vec![0u8; len as usize];
            reader.ReadBytes(&mut png).map_err(&err)?;
            let _ = page.Close();
            let img = image::load_from_memory_with_format(&png, image::ImageFormat::Png).map_err(|_| Fail::Msg("I could not draw this PDF.".into()))?;
            // Pages come with an alpha channel that is fully solid; drop it.
            each(i, count, DynamicImage::ImageRgb8(img.to_rgb8()))?;
        }
        Ok(count)
    }

    // ----- Explorer selection -----

    fn class_of(hwnd: HWND) -> String {
        let mut buf = [0u16; 128];
        // SAFETY: the buffer is valid for its length.
        let n = unsafe { GetClassNameW(hwnd, &mut buf) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    /// Paths selected in the Explorer window (or tab) in front, or on the desktop.
    pub fn explorer_selection() -> Vec<PathBuf> {
        // SAFETY: COM calls on interfaces the shell hands out; every result is checked.
        unsafe {
            // This runs on a short lived thread of its own; a single threaded apartment suits the shell.
            let _com = super::ComScope::single();
            let fg = GetForegroundWindow();
            if fg.is_invalid() {
                return Vec::new();
            }
            let Ok(windows) = CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_LOCAL_SERVER | CLSCTX_INPROC_SERVER) else { return Vec::new() };
            let class = class_of(fg);
            let mut browsers: Vec<IShellBrowser> = Vec::new();
            let browser_of = |disp: &windows::Win32::System::Com::IDispatch| -> Option<IShellBrowser> {
                let sp: IServiceProvider = disp.cast().ok()?;
                sp.QueryService::<IShellBrowser>(&windows::Win32::UI::Shell::SID_STopLevelBrowser).ok()
            };
            if class == "Progman" || class == "WorkerW" {
                let mut hwnd = 0i32;
                if let Ok(disp) = windows.FindWindowSW(&VARIANT::from(0i32), &VARIANT::default(), SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH) {
                    browsers.extend(browser_of(&disp));
                }
            } else if class == "CabinetWClass" || class == "ExploreWClass" {
                // With tabs, every tab is a shell window with the same top window. The tab in
                // front is the first ShellTabWindowClass child.
                let active_tab = FindWindowExW(Some(fg), None, w!("ShellTabWindowClass"), PCWSTR::null()).unwrap_or_default();
                let count = windows.Count().unwrap_or(0);
                for i in 0..count {
                    let Ok(disp) = windows.Item(&VARIANT::from(i)) else { continue };
                    let Ok(app) = disp.cast::<IWebBrowserApp>() else { continue };
                    if app.HWND().map(|h| h.0 as isize != fg.0 as isize).unwrap_or(true) {
                        continue;
                    }
                    let Some(browser) = browser_of(&disp) else { continue };
                    let tab = windows::Win32::System::Ole::IOleWindow::GetWindow(&browser.cast().ok().unwrap_or_else(|| browser.clone().into())).unwrap_or_default();
                    if active_tab.is_invalid() || tab == active_tab {
                        browsers.insert(0, browser);
                    }
                }
                browsers.truncate(1);
            }
            let mut out = Vec::new();
            for browser in browsers {
                let Ok(view) = browser.QueryActiveShellView() else { continue };
                let Ok(folder) = view.cast::<IFolderView>() else { continue };
                let Ok(items) = folder.Items::<IShellItemArray>(SVGIO_SELECTION) else { continue };
                for i in 0..items.GetCount().unwrap_or(0) {
                    let Ok(item) = items.GetItemAt(i) else { continue };
                    if let Ok(name) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                        if let Ok(s) = name.to_string() {
                            out.push(PathBuf::from(s));
                        }
                        CoTaskMemFree(Some(name.0 as _));
                    }
                }
            }
            out
        }
    }

    /// The shell shows a small picture under the cursor while something is dragged; that
    /// window exists only during a drag.
    pub fn drag_in_progress() -> bool {
        // SAFETY: plain window lookups.
        unsafe {
            match FindWindowW(w!("SysDragImage"), PCWSTR::null()) {
                Ok(h) if !h.is_invalid() => IsWindowVisible(h).as_bool(),
                _ => false,
            }
        }
    }

    // ----- Send to -----

    pub fn send_to_link() -> Option<PathBuf> {
        // SAFETY: the returned string is freed after it is copied.
        unsafe {
            let p = SHGetKnownFolderPath(&FOLDERID_SendTo, KF_FLAG_DEFAULT, None).ok()?;
            let dir = PathBuf::from(p.to_string().ok()?);
            CoTaskMemFree(Some(p.0 as _));
            Some(dir.join("Hatchling.lnk"))
        }
    }

    pub fn set_send_to(on: bool) -> Result<(), String> {
        let link = send_to_link().ok_or("I could not find the Send to folder.")?;
        if !on {
            return match std::fs::remove_file(&link) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(_) => Err("I could not remove the Send to entry.".into()),
            };
        }
        let exe = std::env::current_exe().map_err(|_| "I could not find where the app is installed.")?;
        let fail = |_| "I could not add the Send to entry.".to_string();
        // SAFETY: COM calls with valid, nul terminated strings that outlive the calls.
        unsafe {
            let _com = super::ComScope::single();
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).map_err(fail)?;
            let exe_w = HSTRING::from(exe.as_os_str());
            if exe_w.len() >= MAX_PATH as usize {
                return Err("The app is installed in a folder with a very long name.".into());
            }
            shell.SetPath(&exe_w).map_err(fail)?;
            shell.SetDescription(w!("Feed these files to your Hatchling mascot")).map_err(fail)?;
            shell.SetIconLocation(&exe_w, 0).map_err(fail)?;
            let file: IPersistFile = shell.cast().map_err(fail)?;
            file.Save(&HSTRING::from(link.as_os_str()), true).map_err(fail)?;
        }
        Ok(())
    }

    // ----- The key on the Start menu shortcut -----

    /// Where the installer puts the app's Start menu shortcut (for this user).
    pub fn start_menu_link() -> Option<PathBuf> {
        use windows::Win32::UI::Shell::FOLDERID_Programs;
        // SAFETY: the returned string is freed after it is copied.
        unsafe {
            let p = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None).ok()?;
            let dir = PathBuf::from(p.to_string().ok()?);
            CoTaskMemFree(Some(p.0 as _));
            Some(dir.join("Hatchling Desktop.lnk"))
        }
    }

    /// Set the key on a shortcut file (0 clears it). A missing file is made, pointing at `exe`.
    pub fn set_link_hotkey(link: &Path, exe: Option<&Path>, word: u16) -> Result<(), String> {
        use windows::Win32::System::Com::STGM_READWRITE;
        use windows::Win32::UI::Shell::{SHCNE_UPDATEITEM, SHCNF_PATHW, SHChangeNotify};
        let fail = |_| "I could not set the key on the Start menu shortcut.".to_string();
        let link_w = HSTRING::from(link.as_os_str());
        // SAFETY: COM calls with valid, nul terminated strings that outlive the calls.
        unsafe {
            let _com = super::ComScope::single();
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).map_err(fail)?;
            let file: IPersistFile = shell.cast().map_err(fail)?;
            if link.exists() {
                file.Load(&link_w, STGM_READWRITE).map_err(fail)?;
                if shell.GetHotkey().unwrap_or(0) == word {
                    return Ok(());
                }
            } else {
                let exe = exe.ok_or_else(|| fail(windows::core::Error::empty()))?;
                let exe_w = HSTRING::from(exe.as_os_str());
                shell.SetPath(&exe_w).map_err(fail)?;
                shell.SetDescription(w!("Your mascot on the desktop")).map_err(fail)?;
                shell.SetIconLocation(&exe_w, 0).map_err(fail)?;
            }
            shell.SetHotkey(word).map_err(fail)?;
            file.Save(&link_w, true).map_err(fail)?;
            // Tell Explorer, which is what listens for the key.
            SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(link_w.as_ptr() as _), None);
        }
        Ok(())
    }

    /// The key a shortcut file holds (0 for none).
    #[cfg(test)]
    pub fn link_hotkey(link: &Path) -> Option<u16> {
        use windows::Win32::System::Com::STGM_READ;
        // SAFETY: as above.
        unsafe {
            let _com = super::ComScope::single();
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).ok()?;
            let file: IPersistFile = shell.cast().ok()?;
            file.Load(&HSTRING::from(link.as_os_str()), STGM_READ).ok()?;
            shell.GetHotkey().ok()
        }
    }

    // ----- Window shape -----

    /// The part of the mascot window that exists: the rest is not drawn and lets clicks and
    /// drags through to whatever is behind it. Everything is in physical pixels from the
    /// window's corner.
    #[derive(Debug, Clone, PartialEq)]
    pub enum Shape {
        /// The whole window.
        Full,
        /// Rectangles (x, y, width, height) and, if given, a circle (centre x, centre y, radius).
        Parts { rects: Vec<(i32, i32, i32, i32)>, circle: Option<(i32, i32, i32)> },
    }

    pub fn set_window_shape(hwnd: isize, shape: &Shape) {
        use windows::Win32::Graphics::Gdi::{CombineRgn, CreateEllipticRgn, CreateRectRgn, DeleteObject, HRGN, RGN_OR, SetWindowRgn};
        // SAFETY: the regions are created here; the system owns the one passed to SetWindowRgn.
        unsafe {
            let hwnd = HWND(hwnd as _);
            let region: Option<HRGN> = match shape {
                Shape::Full => None,
                Shape::Parts { rects, circle } => {
                    let all = CreateRectRgn(0, 0, 0, 0);
                    for &(x, y, w, h) in rects {
                        let part = CreateRectRgn(x, y, x + w, y + h);
                        CombineRgn(Some(all), Some(all), Some(part), RGN_OR);
                        let _ = DeleteObject(part.into());
                    }
                    if let Some((cx, cy, r)) = *circle {
                        let part = CreateEllipticRgn(cx - r, cy - r, cx + r, cy + r);
                        CombineRgn(Some(all), Some(all), Some(part), RGN_OR);
                        let _ = DeleteObject(part.into());
                    }
                    Some(all)
                }
            };
            SetWindowRgn(hwnd, region, true);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::super::pdf::tests::make_pdf;
    use super::super::testing::*;
    use super::*;
    use serde_json::json;

    #[test]
    fn pdf_pages_become_pictures() {
        init_worker_thread();
        let dir = TempDir::new("native-render");
        let pdf = dir.path("doc.pdf");
        make_pdf(&pdf, "HELLO", 3);
        let out = run_now("pdf.images", &[pdf.clone()], json!({ "format": "png" })).unwrap();
        let folder = &out.outputs[0];
        assert_eq!(folder.file_name().unwrap(), "doc-pictures");
        let mut names: Vec<String> = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["doc-01.png", "doc-02.png", "doc-03.png"]);
        // A4 at 150 dots per inch is about 1240 by 1754.
        let (w, h) = image::image_dimensions(folder.join("doc-01.png")).unwrap();
        assert!((1230..=1250).contains(&w) && (1745..=1765).contains(&h), "{w}x{h}");
        // The page is white with some dark text on it.
        let page = image::open(folder.join("doc-01.png")).unwrap().to_luma8();
        let dark = page.pixels().filter(|p| p.0[0] < 100).count();
        assert!(dark > 200 && dark < (w * h / 10) as usize, "dark pixels: {dark}");
        assert!(pdf_thumb(&pdf, 120).unwrap().starts_with("data:image/"));
        assert!(run_now("pdf.images", &[dir.path("missing.pdf")], json!({})).is_err());
    }

    #[test]
    fn words_in_a_drawn_page_are_read() {
        init_worker_thread();
        let dir = TempDir::new("native-ocr");
        let pdf = dir.path("scan.pdf");
        make_pdf(&pdf, "HELLO WORLD", 1);
        let mut page = None;
        render_pdf(&pdf, 200.0, &mut |_, _, img| {
            page = Some(img);
            Ok(())
        })
        .unwrap();
        let page = page.unwrap();
        match ocr(&page) {
            Ok(text) => assert!(text.to_uppercase().contains("HELLO WORLD"), "read: {text:?}"),
            // A computer with no OCR language pack says so plainly.
            Err(Fail::Msg(m)) => assert!(m.contains("language"), "{m}"),
            Err(e) => panic!("{e:?}"),
        }
        // The same through the action: a picture of the page, fed as an image.
        let png = dir.path("scan.png");
        page.save(&png).unwrap();
        if let Ok(out) = run_now("img.text", &[png], json!({})) {
            assert!(out.text.unwrap().to_uppercase().contains("HELLO WORLD"));
            assert!(out.note.unwrap().contains("words copied"));
        }
    }

    #[test]
    fn keys_become_the_word_a_shortcut_file_stores() {
        assert_eq!(hotkey_word("Ctrl+Alt+H"), Some(0x0648));
        assert_eq!(hotkey_word("ctrl+shift+7"), Some(0x0337));
        assert_eq!(hotkey_word("F5"), Some(0x0074));
        assert_eq!(hotkey_word("Shift+H"), None, "Explorer wants Ctrl or Alt");
        assert_eq!(hotkey_word("Super+H"), None, "a shortcut file cannot hold the Windows key");
        assert_eq!(hotkey_word("Ctrl+Alt"), None);
    }

    #[test]
    fn a_shortcut_file_takes_and_loses_its_key() {
        let dir = std::env::temp_dir().join(format!("hatchling-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let link = dir.join("Test.lnk");
        let exe = std::env::current_exe().unwrap();
        let word = hotkey_word("Ctrl+Alt+H").unwrap();
        win::set_link_hotkey(&link, Some(&exe), word).unwrap();
        assert_eq!(win::link_hotkey(&link), Some(word));
        win::set_link_hotkey(&link, None, 0).unwrap();
        assert_eq!(win::link_hotkey(&link), Some(0));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(win::start_menu_link().unwrap().parent().unwrap().is_dir());
    }

    #[test]
    fn send_to_folder_is_found() {
        let link = win::send_to_link().unwrap();
        assert!(link.parent().unwrap().is_dir());
        assert_eq!(link.file_name().unwrap(), "Hatchling.lnk");
    }
}
