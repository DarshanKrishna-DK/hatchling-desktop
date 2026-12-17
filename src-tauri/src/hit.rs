//! Where the mascot can be touched.
//!
//! The mascot's box is 180 by 220, and the mascot covers only part of it. A click, a hover or
//! a drag counts only on the mascot as it is drawn right now (and on its badge), with a few
//! pixels around it. Everywhere else in the box the mouse goes to whatever is behind.
//!
//! The page knows the drawing: it reads which pixels of the frame are solid and sends that
//! here as a small grid (`set_hit_mask`), again whenever the mascot moves while the cursor is
//! close. This side knows the cursor: it looks about 60 times a second while the cursor is
//! close to the box (a few times a second otherwise), and tells Windows to let the mouse
//! through the window unless the cursor is on the mascot. It also tells the page when the
//! cursor comes onto the mascot and leaves it (`pet:over`), for the wave.
//!
//! Windows: letting the mouse through is the window's "ignore cursor events" switch. While it
//! is on, the page hears nothing from the mouse, which is why the looking is done here.
//!
//! The loop can be a few frames late: a cursor that jumps onto the mascot and presses at once
//! (a touch tap, a pen, remote desktop, an automation tool) would land on the app behind. So a
//! low-level mouse hook (`press_hook`) also watches left and right button presses, and only
//! those: when one comes down on the mascot while the window still lets the mouse through, the
//! window takes the mouse before Windows decides where the press goes. Nothing else is read,
//! kept or logged, and there is no keyboard hook.
//!
//! Letting the mouse through is two styles on Windows, WS_EX_TRANSPARENT and WS_EX_LAYERED
//! (the window layer sets both). 0.4.1 cleared only the first, and a layered window that never
//! had its layer set is not hit by the mouse either, so the press still went past. Both are
//! cleared now. A hidden setting (`pressHook` in config.json) can also send the press again
//! once the window takes the mouse ("resend"), or turn the hook off ("off").
//!
//! Why a hook and not the window's shape: the window region (SetWindowRgn) also clips what is
//! drawn, so a region cut to the mascot's hit mask would crop its soft edges, shadow, tag and
//! music notes. A WebView2 window is not a per-pixel layered window, so Windows cannot hit
//! test it by alpha either, and WM_NCHITTEST's HTTRANSPARENT only passes a press to windows of
//! the same thread, never to the app behind.
//! Elsewhere the switch is left alone (a file dragged over the window must still land on it,
//! and there is no way to see a drag coming there); the page ignores clicks off the mascot.

use crate::feeding::{self, Stage, BOX_H, BOX_W};
use crate::{PET, pet, state};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// The grid the page sends: `cols` by `rows` cells of `cell` logical pixels, from the corner of
/// the mascot's box. A set cell is part of the mascot (the margin is already added).
#[derive(Debug, Clone, PartialEq)]
pub struct Mask {
    cols: usize,
    rows: usize,
    cell: f64,
    bits: Vec<bool>,
}

/// The largest grid accepted: the box at one cell for each logical pixel.
const MAX_CELLS: usize = 400 * 400;

impl Mask {
    /// From run lengths: cells off, cells on, cells off and so on, row after row. Cells left
    /// over at the end are off. `None` for sizes or lengths that make no sense.
    pub fn from_runs(cols: usize, rows: usize, cell: f64, runs: &[u32]) -> Option<Self> {
        let total = cols.checked_mul(rows)?;
        if cols == 0 || rows == 0 || total > MAX_CELLS || !(0.5..=32.0).contains(&cell) {
            return None;
        }
        let mut bits = Vec::with_capacity(total);
        let mut on = false;
        for &n in runs {
            let n = n as usize;
            if bits.len() + n > total {
                return None;
            }
            bits.resize(bits.len() + n, on);
            on = !on;
        }
        bits.resize(total, false);
        Some(Self { cols, rows, cell, bits })
    }

    /// Is the point (logical pixels from the corner of the box) on the mascot?
    pub fn hit(&self, x: f64, y: f64) -> bool {
        if x < 0.0 || y < 0.0 {
            return false;
        }
        let (c, r) = ((x / self.cell) as usize, (y / self.cell) as usize);
        c < self.cols && r < self.rows && self.bits[r * self.cols + c]
    }

    /// The smallest rectangle around the mascot: left, top, right, bottom in logical pixels
    /// from the corner of the box. `None` when nothing is drawn.
    pub fn bounds(&self) -> Option<(f64, f64, f64, f64)> {
        let (mut l, mut t, mut r, mut b) = (usize::MAX, usize::MAX, 0usize, 0usize);
        for (i, on) in self.bits.iter().enumerate() {
            if *on {
                let (c, row) = (i % self.cols, i / self.cols);
                l = l.min(c);
                t = t.min(row);
                r = r.max(c + 1);
                b = b.max(row + 1);
            }
        }
        (l != usize::MAX).then(|| (l as f64 * self.cell, t as f64 * self.cell, r as f64 * self.cell, b as f64 * self.cell))
    }

    fn is_empty(&self) -> bool {
        !self.bits.iter().any(|b| *b)
    }
}

/// What the cursor loop knows at one look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub stage: Stage,
    /// The cursor is on the mascot or its badge.
    pub on_mascot: bool,
    /// The cursor is on a result card or a note (the rectangles of `Stage::Parts`).
    pub on_part: bool,
    /// A file is being dragged somewhere on screen (and not out of our own window).
    pub file_drag: bool,
    /// A mouse button is held down.
    pub button_down: bool,
    /// The window takes the mouse right now.
    pub taking: bool,
}

/// Should the window take the mouse?
///
/// - The ring is open: all of it does.
/// - A file is being dragged: all that shows does, so the drop lands (the stage grows a
///   circle around the mascot for it).
/// - A button is held: nothing changes until it is let go. A drag of the mascot keeps its
///   window, and a drag that started in another app is not taken from it half way.
/// - Else: only on the mascot, its badge and a card or note.
pub fn takes_mouse(l: Look) -> bool {
    if l.stage == Stage::Full || l.file_drag {
        return true;
    }
    if l.button_down {
        return l.taking;
    }
    l.on_mascot || (l.stage == Stage::Parts && l.on_part)
}

/// Is the user's drag of the mascot over?
///
/// Where the mascot is dropped becomes its home, so this must be the user's own drag from the
/// press to the release, and nothing else: the app also moves the window (walks, stepping
/// aside for the ring, coming when called), and a late or slow message about one of those
/// moves must never be read as a drag.
///
/// - `button`: is a mouse button held? `None` where the system does not say.
/// - `since_start`: time since the drag began.
/// - `since_move`: time since the window last moved.
///
/// With the button known: over when it is up and the window has come to rest. Without: over
/// when the window has stood still for a good second.
pub fn drag_over(button: Option<bool>, since_start: Duration, since_move: Duration) -> bool {
    match button {
        Some(true) => false,
        Some(false) => since_start >= Duration::from_millis(120) && since_move >= Duration::from_millis(120),
        None => since_start >= Duration::from_millis(1200) && since_move >= Duration::from_millis(1200),
    }
}

/// A drag of the mascot by the user, while it lasts.
struct Drag {
    started: Instant,
    last_move: Instant,
}

/// What the press hook needs to know, kept fresh by the cursor loop. Physical pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Geom {
    /// The mascot window.
    pub hwnd: isize,
    /// The corner of the mascot's box on screen, and the window's scale.
    pub box_x: f64,
    pub box_y: f64,
    pub scale: f64,
    /// The corner of the window on screen (physical pixels).
    pub win_x: f64,
    pub win_y: f64,
    /// What the stage shows, and the open cards and other parts in it (window, logical pixels).
    pub stage: Stage,
    pub parts: Vec<[f64; 4]>,
    /// The window takes the mouse already.
    pub taking: bool,
}

/// Does a press at (`x`, `y`) on screen (physical pixels) land on the mascot, or on an open
/// card, while the window still lets the mouse through? Only then does the hook step in. The
/// same places the cursor loop takes the mouse for (see `takes_mouse`).
pub fn press_needs_taking(g: &Geom, mask: Option<&Mask>, x: i32, y: i32) -> bool {
    if g.taking || g.scale <= 0.0 {
        return false;
    }
    if g.stage == Stage::Full {
        return true;
    }
    if g.stage == Stage::Parts {
        // As the cursor loop: one pixel of slack around each part.
        let (wx, wy) = ((x as f64 - g.win_x) / g.scale, (y as f64 - g.win_y) / g.scale);
        if g.parts.iter().any(|r| wx >= r[0] - 1.0 && wy >= r[1] - 1.0 && wx < r[0] + r[2] + 1.0 && wy < r[1] + r[3] + 1.0) {
            return true;
        }
    }
    let (lx, ly) = ((x as f64 - g.box_x) / g.scale, (y as f64 - g.box_y) / g.scale);
    if !(0.0..BOX_W).contains(&lx) || !(0.0..BOX_H).contains(&ly) {
        return false;
    }
    mask.map_or(true, |m| m.hit(lx, ly))
}

/// What the press hook does with presses on the mascot (the hidden `pressHook` setting).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressMode {
    /// Let the window take the mouse before the press is routed (the default).
    Take,
    /// The same, and send the press again, marked, so it is routed afresh.
    Resend,
    /// The kill switch: the hook passes everything.
    Off,
}

impl PressMode {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => PressMode::Off,
            "resend" => PressMode::Resend,
            _ => PressMode::Take,
        }
    }
    fn code(self) -> u8 {
        self as u8
    }
    #[cfg_attr(not(windows), allow(dead_code))]
    fn from_code(c: u8) -> Self {
        match c {
            1 => PressMode::Resend,
            2 => PressMode::Off,
            _ => PressMode::Take,
        }
    }
}

/// The mark on a press the hook sends again (dwExtraInfo), so it passes it the second time.
/// Not the pen and touch mark (0xFF515700 in the top bits) nor anything else we know of.
pub const RESENT_MARK: usize = 0x4854_C1C4;

/// A button press as the hook sees it.
#[derive(Debug, Clone, Copy)]
pub struct Press {
    /// The left or the right button. Other buttons are never touched.
    pub left_or_right: bool,
    /// The press carries our mark: it is one we sent.
    pub marked: bool,
    /// Another window of this app (Settings, a dialog) is in front: leave the mouse alone.
    pub own_window_in_front: bool,
    /// It lands on the mascot or an open card while the window still lets the mouse through.
    pub on_mascot: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressAction {
    Pass,
    Take,
    /// Take the mouse, drop this press and send it again, marked.
    TakeAndResend,
}

pub fn press_action(mode: PressMode, p: Press) -> PressAction {
    if p.marked || mode == PressMode::Off || !p.left_or_right || p.own_window_in_front || !p.on_mascot {
        return PressAction::Pass;
    }
    match mode {
        PressMode::Resend => PressAction::TakeAndResend,
        _ => PressAction::Take,
    }
}

/// The hidden setting, as the hook reads it (kept fresh by the cursor loop).
static PRESS_MODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// The mascot as the loop last saw it. `None` while hidden or signed out: the hook does nothing.
static GEOM: Mutex<Option<Geom>> = Mutex::new(None);
/// The hook made the window take the mouse: the loop catches up (and tells the window layer).
static TAKEN_BY_HOOK: AtomicBool = AtomicBool::new(false);
static APP: std::sync::OnceLock<AppHandle> = std::sync::OnceLock::new();

#[derive(Default)]
pub struct HitState {
    mask: Mutex<Option<Mask>>,
    /// The cursor is on the mascot (what the page was last told).
    over: AtomicBool,
    drag: Mutex<Option<Drag>>,
}

/// The user started to drag the mascot (the page saw the press and the first few pixels).
#[tauri::command]
pub fn drag_started(app: AppHandle) {
    if let Some(st) = hit_state(&app) {
        let now = Instant::now();
        *st.drag.lock().unwrap() = Some(Drag { started: now, last_move: now });
    }
}

/// The mascot's window moved. Only counted while the user drags it.
pub fn window_moved(app: &AppHandle) {
    if let Some(st) = hit_state(app) {
        if let Some(d) = st.drag.lock().unwrap().as_mut() {
            d.last_move = Instant::now();
        }
    }
}

/// While the user drags the mascot: once the drag is over, tell the page where it was put
/// (`pet:dropped`, the corner of its box in physical pixels). That is the only way a place
/// becomes home, apart from "Stay here".
fn watch_drag(app: &AppHandle) {
    let Some(st) = hit_state(app) else { return };
    let mut drag = st.drag.lock().unwrap();
    let Some(d) = drag.as_ref() else { return };
    if !drag_over(button_state(), d.started.elapsed(), d.last_move.elapsed()) {
        return;
    }
    *drag = None;
    drop(drag);
    if let Some(p) = pet(app).and_then(|win| feeding::box_position(app, &win)) {
        let _ = app.emit_to(PET, "pet:dropped", serde_json::json!({ "x": p.0, "y": p.1 }));
    }
}

fn hit_state(app: &AppHandle) -> Option<tauri::State<'_, HitState>> {
    app.try_state::<HitState>()
}

/// The page read a new frame: this is where the mascot is now.
#[tauri::command]
pub fn set_hit_mask(app: AppHandle, cols: u32, rows: u32, cell: f64, runs: Vec<u32>) -> Result<(), String> {
    let mask = Mask::from_runs(cols as usize, rows as usize, cell, &runs).ok_or("That is not a mask.")?;
    if let Some(st) = hit_state(&app) {
        // Nothing drawn (the mascot is still loading): keep the old shape, or the whole box.
        *st.mask.lock().unwrap() = (!mask.is_empty()).then_some(mask);
    }
    Ok(())
}

/// Is the point (logical pixels from the corner of the box) on the mascot? Before the first
/// mask arrives the whole box counts, so the mascot can always be reached.
fn on_mascot(app: &AppHandle, x: f64, y: f64) -> bool {
    if !(0.0..BOX_W).contains(&x) || !(0.0..BOX_H).contains(&y) {
        return false;
    }
    match hit_state(app).and_then(|s| s.mask.lock().ok().map(|m| m.as_ref().map(|m| m.hit(x, y)))) {
        Some(Some(hit)) => hit,
        _ => true,
    }
}

/// The rectangle around the drawn mascot on screen, in physical pixels: left, top, right,
/// bottom. The whole box until the page has sent a mask.
pub fn mascot_rect(app: &AppHandle, win: &tauri::WebviewWindow) -> Option<(f64, f64, f64, f64)> {
    let (bx, by) = feeding::box_position(app, win)?;
    let f = win.scale_factor().ok()?;
    let b = hit_state(app)
        .and_then(|s| s.mask.lock().ok().and_then(|m| m.as_ref().and_then(|m| m.bounds())))
        .unwrap_or((0.0, 0.0, BOX_W, BOX_H));
    Some((bx as f64 + b.0 * f, by as f64 + b.1 * f, bx as f64 + b.2 * f, by as f64 + b.3 * f))
}

/// Is a mouse button held down? `None` where this is not known.
#[cfg(windows)]
fn button_state() -> Option<bool> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON};
    // SAFETY: reads the state of three mouse buttons.
    Some(unsafe { [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|k| (GetAsyncKeyState(k.0 as i32) as u16 & 0x8000) != 0) })
}

#[cfg(not(windows))]
fn button_state() -> Option<bool> {
    None
}

fn button_down() -> bool {
    button_state().unwrap_or(false)
}

/// How far around the box the cursor counts as close (logical pixels): the loop looks often
/// in there, and seldom outside.
const CLOSE: f64 = 90.0;

/// Follow the cursor and switch the window between taking the mouse and letting it through.
pub fn spawn(app: &AppHandle) {
    app.manage(HitState::default());
    let _ = APP.set(app.clone());
    #[cfg(windows)]
    press_hook::spawn();
    let app = app.clone();
    std::thread::spawn(move || {
        // The window starts by taking the mouse (the page is not up yet).
        let mut taking = true;
        let mut close = true;
        loop {
            std::thread::sleep(Duration::from_millis(if close { 16 } else { 90 }));
            if state(&app).hidden.load(Ordering::SeqCst) || !crate::access::unlocked(&app) {
                if let Ok(mut g) = GEOM.lock() {
                    *g = None;
                }
                // Hidden in the middle of a drag: there is no drop to tell.
                if let Some(st) = hit_state(&app) {
                    *st.drag.lock().unwrap() = None;
                }
                close = false;
                continue;
            }
            watch_drag(&app);
            if let Ok(cfg) = state(&app).cfg.try_lock() {
                PRESS_MODE.store(PressMode::parse(&cfg.press_hook).code(), Ordering::Relaxed);
            }
            let Some(win) = pet(&app) else { continue };
            let (Ok(c), Ok(w), Some(b), Ok(f)) = (app.cursor_position(), win.outer_position(), feeding::box_position(&app, &win), win.scale_factor()) else { continue };
            // The cursor from the corner of the box and of the window, in logical pixels.
            let (x, y) = ((c.x - b.0 as f64) / f, (c.y - b.1 as f64) / f);
            let (wx, wy) = ((c.x - w.x as f64) / f, (c.y - w.y as f64) / f);
            let (stage, parts) = feeding::stage_and_parts(&app);
            close = stage != Stage::Box || ((-CLOSE..BOX_W + CLOSE).contains(&x) && (-CLOSE..BOX_H + CLOSE).contains(&y));
            let on = on_mascot(&app, x, y);
            let look = Look {
                stage,
                on_mascot: on,
                on_part: parts.iter().any(|r| wx >= r[0] - 1.0 && wy >= r[1] - 1.0 && wx < r[0] + r[2] + 1.0 && wy < r[1] + r[3] + 1.0),
                file_drag: close && feeding::file_drag_in_progress(&app),
                button_down: button_down(),
                taking,
            };
            if TAKEN_BY_HOOK.swap(false, Ordering::SeqCst) && !taking {
                // The hook let a press through to the mascot: the window takes the mouse now.
                // Tell the window layer too, so its own record of the switch agrees.
                if win.set_ignore_cursor_events(false).is_ok() {
                    taking = true;
                }
            }
            let look = Look { taking, ..look };
            let want = takes_mouse(look);
            if cfg!(windows) && want != taking && win.set_ignore_cursor_events(!want).is_ok() {
                taking = want;
            }
            // Only Windows has the press hook that reads this, and only Windows windows have an hwnd.
            #[cfg(windows)]
            if let (Ok(mut g), Ok(hwnd)) = (GEOM.lock(), win.hwnd()) {
                *g = Some(Geom {
                    hwnd: hwnd.0 as isize,
                    box_x: b.0 as f64,
                    box_y: b.1 as f64,
                    scale: f,
                    win_x: w.x as f64,
                    win_y: w.y as f64,
                    stage,
                    parts: parts.clone(),
                    taking,
                });
            }
            if let Some(st) = hit_state(&app) {
                // The wave is for a cursor that comes to the mascot, not for one that is
                // dragged across it with a button down.
                let over = on && stage == Stage::Box && !(look.button_down && !taking);
                if st.over.swap(over, Ordering::SeqCst) != over {
                    let _ = app.emit_to(PET, "pet:over", over);
                }
            }
        }
    });
}

/// Windows: the press hook. Its own thread runs a message loop, as low-level hooks need.
#[cfg(windows)]
mod press_hook {
    use super::{APP, GEOM, PRESS_MODE, Press, PressAction, PressMode, RESENT_MARK, TAKEN_BY_HOOK, hit_state, press_action, press_needs_taking};
    use std::sync::atomic::Ordering;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_RIGHTDOWN, MOUSEINPUT, SendInput};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GWL_EXSTYLE, GetForegroundWindow, GetMessageW, GetWindowLongPtrW, GetWindowThreadProcessId, HC_ACTION, MSG, MSLLHOOKSTRUCT,
        SetWindowLongPtrW, SetWindowsHookExW, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_RBUTTONDOWN, WS_EX_LAYERED, WS_EX_TRANSPARENT,
    };

    pub fn spawn() {
        std::thread::spawn(|| {
            // SAFETY: the hook procedure below is a plain function, and this thread keeps
            // pumping messages for as long as the app runs, as a low-level hook requires.
            unsafe {
                if SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0).is_err() {
                    return;
                }
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
            }
        });
    }

    /// Every mouse event on the system passes here. Only a left or right button press is looked
    /// at, and only its point and mark; nothing is kept. Button releases always pass: the hook
    /// never drops one, so a button can never stay down.
    unsafe extern "system" fn on_mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        let msg = w.0 as u32;
        if code == HC_ACTION as i32 && (msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN) {
            // SAFETY: for WH_MOUSE_LL with HC_ACTION, l points to an MSLLHOOKSTRUCT.
            let info = unsafe { &*(l.0 as *const MSLLHOOKSTRUCT) };
            if on_press(msg == WM_LBUTTONDOWN, info.pt.x, info.pt.y, info.dwExtraInfo) {
                return LRESULT(1); // this press is dropped: its marked copy follows
            }
        }
        // SAFETY: passes the event on, as every hook must.
        unsafe { CallNextHookEx(None, code, w, l) }
    }

    /// True when the press is dropped because a marked copy was sent. Never waits: a hook that
    /// blocks would stall every mouse on the system.
    fn on_press(left: bool, x: i32, y: i32, extra: usize) -> bool {
        let mode = PressMode::from_code(PRESS_MODE.load(Ordering::Relaxed));
        if extra == RESENT_MARK || mode == PressMode::Off {
            return false;
        }
        let Some(geom) = GEOM.try_lock().ok().and_then(|g| g.clone()) else { return false };
        let Some(app) = APP.get() else { return false };
        let Some(st) = hit_state(app) else { return false };
        let on_mascot = match st.mask.try_lock() {
            Ok(mask) => press_needs_taking(&geom, mask.as_ref(), x, y),
            Err(_) => return false,
        };
        let pet = HWND(geom.hwnd as _);
        let press = Press { left_or_right: true, marked: false, own_window_in_front: own_window_in_front(pet), on_mascot };
        let action = press_action(mode, press);
        if action == PressAction::Pass {
            return false;
        }
        // SAFETY: reads and changes the extended style of our own window: both styles that let
        // the mouse through go, as the window layer clears them when the window takes the mouse.
        unsafe {
            let ex = GetWindowLongPtrW(pet, GWL_EXSTYLE);
            let through = (WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) as isize;
            if ex & through != 0 {
                SetWindowLongPtrW(pet, GWL_EXSTYLE, ex & !through);
            }
        }
        if let Ok(mut g) = GEOM.try_lock() {
            if let Some(g) = g.as_mut() {
                g.taking = true;
            }
        }
        TAKEN_BY_HOOK.store(true, Ordering::SeqCst);
        action == PressAction::TakeAndResend && resend(left)
    }

    /// Another window of this app is in front (Settings, a dialog): the hook keeps out.
    fn own_window_in_front(pet: HWND) -> bool {
        // SAFETY: plain reads of the foreground window and the process that owns it.
        unsafe {
            let fg = GetForegroundWindow();
            if fg.0.is_null() || fg == pet {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            pid == std::process::id()
        }
    }

    /// Send the press again where the cursor is, marked. Only the press: its release is the
    /// user's own and comes after it. False if it could not be sent (then the original passes).
    fn resend(left: bool) -> bool {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: if left { MOUSEEVENTF_LEFTDOWN } else { MOUSEEVENTF_RIGHTDOWN },
                    time: 0,
                    dwExtraInfo: RESENT_MARK,
                },
            },
        };
        // SAFETY: one well-formed mouse input.
        unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 6 by 4 grid of 10 pixel cells with a 2 by 2 block set at column 2, row 1.
    fn block() -> Mask {
        // Row 0: 6 off. Row 1: 2 off, 2 on, 2 off. Row 2: the same. Row 3: off.
        Mask::from_runs(6, 4, 10.0, &[8, 2, 4, 2]).unwrap()
    }

    #[test]
    fn the_press_hook_acts_only_on_a_left_or_right_press_on_the_mascot() {
        let on = Press { left_or_right: true, marked: false, own_window_in_front: false, on_mascot: true };
        assert_eq!(press_action(PressMode::Take, on), PressAction::Take);
        assert_eq!(press_action(PressMode::Resend, on), PressAction::TakeAndResend);
        // The kill switch passes everything.
        assert_eq!(press_action(PressMode::Off, on), PressAction::Pass);
        // A press we sent ourselves passes, whatever else is true: it is never sent twice.
        for mode in [PressMode::Take, PressMode::Resend, PressMode::Off] {
            assert_eq!(press_action(mode, Press { marked: true, ..on }), PressAction::Pass);
            // The middle and side buttons are never touched.
            assert_eq!(press_action(mode, Press { left_or_right: false, ..on }), PressAction::Pass);
            // Settings or a dialog of ours in front: keep out.
            assert_eq!(press_action(mode, Press { own_window_in_front: true, ..on }), PressAction::Pass);
            // Beside the mascot, or the window takes the mouse already.
            assert_eq!(press_action(mode, Press { on_mascot: false, ..on }), PressAction::Pass);
        }
    }

    #[test]
    fn the_hidden_press_setting_reads_loosely_and_defaults_to_take() {
        assert_eq!(PressMode::parse(""), PressMode::Take);
        assert_eq!(PressMode::parse("take"), PressMode::Take);
        assert_eq!(PressMode::parse("something else"), PressMode::Take);
        assert_eq!(PressMode::parse(" Resend "), PressMode::Resend);
        assert_eq!(PressMode::parse("OFF"), PressMode::Off);
        for m in [PressMode::Take, PressMode::Resend, PressMode::Off] {
            assert_eq!(PressMode::from_code(m.code()), m);
        }
        // The mark is not the pen and touch mark Windows puts on mouse input from a screen.
        assert_ne!(RESENT_MARK & 0xFFFF_FF00, 0xFF51_5700);
        // The setting is saved and read back, and an old config file without it is fine.
        let cfg: crate::config::Config = serde_json::from_str(r#"{"pressHook":"resend"}"#).unwrap();
        assert_eq!(PressMode::parse(&cfg.press_hook), PressMode::Resend);
        let old: crate::config::Config = serde_json::from_str("{}").unwrap();
        assert_eq!(PressMode::parse(&old.press_hook), PressMode::Take);
    }

    #[test]
    fn the_press_hook_steps_in_only_for_a_press_on_the_mascot_that_would_go_through() {
        // The box at (1000, 500) on a 125% screen; the mask's block is 20..40 by 10..30 logical.
        let g = Geom { hwnd: 1, box_x: 1000.0, box_y: 500.0, scale: 1.25, win_x: 825.0, win_y: 112.5, stage: Stage::Box, parts: Vec::new(), taking: false };
        let m = block();
        // On the block: (30, 20) logical is (1037.5, 525) physical.
        assert!(press_needs_taking(&g, Some(&m), 1037, 525));
        // In the box but beside the mascot: the press belongs to the app behind.
        assert!(!press_needs_taking(&g, Some(&m), 1005, 505));
        // Outside the box.
        assert!(!press_needs_taking(&g, Some(&m), 990, 525));
        assert!(!press_needs_taking(&g, Some(&m), 1000 + (BOX_W * 1.25) as i32 + 2, 525));
        // The window takes the mouse already: nothing to do.
        assert!(!press_needs_taking(&Geom { taking: true, ..g.clone() }, Some(&m), 1037, 525));
        // Before the page has sent a mask, the whole box counts (as for the cursor loop).
        assert!(press_needs_taking(&g, None, 1005, 505));
        // A broken scale never matches.
        assert!(!press_needs_taking(&Geom { scale: 0.0, ..g }, None, 1005, 505));
    }

    #[test]
    fn the_press_hook_also_steps_in_for_a_press_on_an_open_card() {
        // The window's corner at (825, 112.5) on a 125% screen: the box is 140, 310 logical in.
        // A card at 120..340 by 40..200 logical in the window.
        let card = [120.0, 40.0, 220.0, 160.0];
        let g = Geom { hwnd: 1, box_x: 1000.0, box_y: 500.0, scale: 1.25, win_x: 825.0, win_y: 112.5, stage: Stage::Parts, parts: vec![card], taking: false };
        let m = block();
        let at = |lx: f64, ly: f64| ((825.0 + lx * 1.25) as i32, (112.5 + ly * 1.25) as i32);
        // A button near the card's lower left corner ("Not now"), and the middle of the card.
        let (x, y) = at(150.0, 185.0);
        assert!(press_needs_taking(&g, Some(&m), x, y));
        let (x, y) = at(230.0, 120.0);
        assert!(press_needs_taking(&g, Some(&m), x, y));
        // Beside the card: the desktop's.
        let (x, y) = at(60.0, 120.0);
        assert!(!press_needs_taking(&g, Some(&m), x, y));
        let (x, y) = at(230.0, 230.0);
        assert!(!press_needs_taking(&g, Some(&m), x, y));
        // The mascot still counts while a card is open.
        assert!(press_needs_taking(&g, Some(&m), 1037, 525));
        // Cards count only on the parts stage: with the box stage the same point goes through.
        let (x, y) = at(230.0, 120.0);
        assert!(!press_needs_taking(&Geom { stage: Stage::Box, ..g.clone() }, Some(&m), x, y));
        // The full stage (a card on its way in) takes every press in the window.
        assert!(press_needs_taking(&Geom { stage: Stage::Full, ..g.clone() }, Some(&m), x, y));
        // Already taking the mouse: nothing to do.
        assert!(!press_needs_taking(&Geom { taking: true, ..g }, Some(&m), x, y));
    }

    #[test]
    fn a_point_counts_only_on_the_mascot() {
        let m = block();
        assert!(m.hit(20.0, 10.0) && m.hit(39.9, 29.9) && m.hit(30.0, 20.0));
        // Just beside it, in the same box: not the mascot.
        assert!(!m.hit(19.9, 15.0) && !m.hit(40.0, 15.0) && !m.hit(25.0, 9.9) && !m.hit(25.0, 30.0));
        // Outside the grid, and before the corner.
        assert!(!m.hit(-1.0, 15.0) && !m.hit(25.0, -0.1) && !m.hit(60.0, 15.0) && !m.hit(25.0, 40.0) && !m.hit(1e9, 1e9));
        assert_eq!(m.bounds(), Some((20.0, 10.0, 40.0, 30.0)));
    }

    #[test]
    fn masks_that_make_no_sense_are_refused() {
        assert!(Mask::from_runs(0, 4, 3.0, &[]).is_none());
        assert!(Mask::from_runs(6, 4, 0.0, &[]).is_none());
        assert!(Mask::from_runs(6, 4, f64::NAN, &[]).is_none());
        assert!(Mask::from_runs(6, 4, 3.0, &[25]).is_none(), "more cells than the grid has");
        assert!(Mask::from_runs(100_000, 100_000, 3.0, &[]).is_none());
        assert!(Mask::from_runs(usize::MAX, 2, 3.0, &[]).is_none());
        // Short runs are padded with empty cells; an empty mask has no bounds.
        let empty = Mask::from_runs(6, 4, 3.0, &[]).unwrap();
        assert!(empty.is_empty() && empty.bounds().is_none() && !empty.hit(1.0, 1.0));
        // Starting with cells that are on: a first run of nothing.
        let full = Mask::from_runs(2, 2, 3.0, &[0, 4]).unwrap();
        assert!(full.hit(0.0, 0.0) && full.hit(5.9, 5.9));
    }

    fn look(stage: Stage) -> Look {
        Look { stage, on_mascot: false, on_part: false, file_drag: false, button_down: false, taking: false }
    }

    #[test]
    fn the_mouse_goes_through_everywhere_but_the_mascot() {
        // Beside the mascot, inside its box: through.
        assert!(!takes_mouse(look(Stage::Box)));
        assert!(takes_mouse(Look { on_mascot: true, ..look(Stage::Box) }));
        // A card or a note takes the mouse too, but only while it shows.
        assert!(takes_mouse(Look { on_part: true, ..look(Stage::Parts) }));
        assert!(!takes_mouse(Look { on_part: true, ..look(Stage::Box) }));
        assert!(!takes_mouse(look(Stage::Parts)));
        // The open ring takes it everywhere.
        assert!(takes_mouse(look(Stage::Full)));
    }

    #[test]
    fn a_dragged_file_can_always_land() {
        // Off the mascot, button down (a drag holds it), window letting the mouse through.
        assert!(takes_mouse(Look { file_drag: true, button_down: true, ..look(Stage::Box) }));
        assert!(takes_mouse(Look { file_drag: true, button_down: true, ..look(Stage::Halo) }));
    }

    #[test]
    fn a_drag_ends_at_the_release_and_not_before() {
        let ms = Duration::from_millis;
        // Held: never over, however long the mascot is held still (the home must not be set
        // half way, and the app must not take the pause for the end).
        assert!(!drag_over(Some(true), ms(0), ms(0)));
        assert!(!drag_over(Some(true), ms(60_000), ms(60_000)));
        // Released: over once the window rests. Not in the instant the drag begins.
        assert!(!drag_over(Some(false), ms(40), ms(40)));
        assert!(!drag_over(Some(false), ms(5_000), ms(30)), "still sliding into place");
        assert!(drag_over(Some(false), ms(5_000), ms(200)));
        // A click with a small wobble: over at once, where it stood.
        assert!(drag_over(Some(false), ms(150), ms(150)));
        // The system does not say whether a button is held: wait for a good second of rest.
        assert!(!drag_over(None, ms(3_000), ms(400)));
        assert!(!drag_over(None, ms(600), ms(600)));
        assert!(drag_over(None, ms(3_000), ms(1_300)));
    }

    #[test]
    fn a_held_button_changes_nothing() {
        // Dragging the mascot: the cursor may run ahead of it, the window keeps the mouse.
        assert!(takes_mouse(Look { button_down: true, taking: true, ..look(Stage::Box) }));
        // Selecting text in the app behind and sweeping over the mascot: it stays with that app.
        assert!(!takes_mouse(Look { button_down: true, on_mascot: true, taking: false, ..look(Stage::Box) }));
        // Let go on the mascot: now it takes the mouse.
        assert!(takes_mouse(Look { on_mascot: true, taking: false, ..look(Stage::Box) }));
    }
}
