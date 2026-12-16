//! Files dropped on the mascot (Windows).
//!
//! The web view's own drop target is put on the windows of WebView2 that exist when the web
//! view is made. The mascot window starts hidden, and WebView2 makes the windows that are
//! really under the pointer later, so a drop from File Explorer landed on WebView2's own target,
//! which turns files away. Here our own target goes on every window of the mascot's web view
//! once the page is up, and it tells the page the same things: enter, over, drop and leave.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};
use windows::core::{implement, Ref, Result as WinResult, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, POINTL};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY,
    DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::EnumChildWindows;

use crate::PET;

/// The windows that carry our target, and the targets (kept alive while registered).
static MINE: Mutex<Vec<isize>> = Mutex::new(Vec::new());

thread_local! {
    static TARGETS: RefCell<Vec<IDropTarget>> = const { RefCell::new(Vec::new()) };
}

/// Put our drop target on the mascot's web view, now and a few times while WebView2 settles.
pub fn attach(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        for wait in [0u64, 800, 2500, 6000] {
            std::thread::sleep(Duration::from_millis(wait));
            let a = app.clone();
            let _ = app.run_on_main_thread(move || register_all(&a));
        }
    });
}

fn register_all(app: &AppHandle) {
    let Some(win) = app.get_webview_window(PET) else { return };
    let Ok(top) = win.hwnd() else { return };
    let top = HWND(top.0);
    let mut kids: Vec<HWND> = Vec::new();
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        // SAFETY: l is the address of `kids` above, alive for the whole enumeration.
        unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
        true.into()
    }
    // SAFETY: plain enumeration of our own window's children.
    let _ = unsafe { EnumChildWindows(Some(top), Some(each), LPARAM(&mut kids as *mut _ as isize)) };
    let mut mine = MINE.lock().unwrap();
    mine.retain(|h| kids.iter().any(|k| k.0 as isize == *h));
    for h in kids {
        if mine.contains(&(h.0 as isize)) {
            continue;
        }
        let target: IDropTarget = Target { app: app.clone(), top, ok: Cell::new(false) }.into();
        // SAFETY: called on the main (OLE) thread; the window is ours and alive.
        unsafe {
            let _ = RevokeDragDrop(h);
            if RegisterDragDrop(h, &target).is_ok() {
                mine.push(h.0 as isize);
                TARGETS.with(|t| t.borrow_mut().push(target));
            }
        }
    }
}

#[implement(IDropTarget)]
struct Target {
    app: AppHandle,
    top: HWND,
    /// The drag holds files.
    ok: Cell<bool>,
}

impl Target {
    fn send(&self, kind: &str, pt: &POINTL, paths: Vec<PathBuf>) {
        let mut p = POINT { x: pt.x, y: pt.y };
        // SAFETY: plain coordinate change on our own window.
        let _ = unsafe { ScreenToClient(self.top, &mut p) };
        let _ = self.app.emit_to(PET, "feed:os-drop", json!({ "type": kind, "paths": paths, "position": { "x": p.x, "y": p.y } }));
    }
}

/// The file paths in a drag, if it holds files.
fn paths_of(data: Ref<'_, IDataObject>) -> Option<Vec<PathBuf>> {
    let data = data.as_ref()?;
    let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    // SAFETY: standard CF_HDROP read; the medium is released below.
    unsafe {
        let mut medium = data.GetData(&fmt).ok()?;
        let drop = HDROP(medium.u.hGlobal.0 as _);
        let n = DragQueryFileW(drop, u32::MAX, None);
        let mut out = Vec::with_capacity(n as usize);
        for i in 0..n {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            DragQueryFileW(drop, i, Some(&mut buf));
            out.push(PathBuf::from(OsString::from_wide(&buf[..len])));
        }
        ReleaseStgMedium(&mut medium);
        (!out.is_empty()).then_some(out)
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<'_, IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> WinResult<()> {
        let paths = paths_of(data);
        self.ok.set(paths.is_some());
        // SAFETY: OLE hands a valid pointer.
        unsafe { *effect = if paths.is_some() { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        if let Some(p) = paths {
            self.send("enter", pt, p);
        }
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> WinResult<()> {
        // SAFETY: OLE hands a valid pointer.
        unsafe { *effect = if self.ok.get() { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        if self.ok.get() {
            self.send("over", pt, Vec::new());
        }
        Ok(())
    }

    fn DragLeave(&self) -> WinResult<()> {
        if self.ok.replace(false) {
            let _ = self.app.emit_to(PET, "feed:os-drop", json!({ "type": "leave" }));
        }
        Ok(())
    }

    fn Drop(&self, data: Ref<'_, IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> WinResult<()> {
        let paths = paths_of(data);
        self.ok.set(false);
        // SAFETY: OLE hands a valid pointer.
        unsafe { *effect = if paths.is_some() { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        if let Some(p) = paths {
            self.send("drop", pt, p);
        }
        Ok(())
    }
}
