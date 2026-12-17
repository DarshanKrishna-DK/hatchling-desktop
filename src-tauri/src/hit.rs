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
//! low-level mouse hook (`press_hook`) also looks at where the cursor goes: when it comes onto
//! the mascot's drawn shape or an open card while the window still lets the mouse through, the
//! window takes the mouse there and then, before a press can follow. Windows picks the window a
//! press goes to as the cursor arrives, so taking it at the press itself (0.4.2) was mostly too
//! late. Leaving is left to the loop. The hook reads only the point and whether it is a move or
//! a left or right press; nothing is kept or logged, and there is no keyboard hook.
//!
//! Letting the mouse through is two styles on Windows, WS_EX_TRANSPARENT and WS_EX_LAYERED
//! (the window layer sets both), and the hook clears both. A hidden setting (`pressHook` in
//! config.json) set to "off" turns the hook off.
//!
//! Why a hook and not the window's shape: the window region (SetWindowRgn) also clips what is
//! drawn, so a region cut to the mascot's hit mask would crop its soft edges, shadow, tag and
//! music notes. A WebView2 window is not a per-pixel layered window, so Windows cannot hit
//! test it by alpha either, and WM_NCHITTEST's HTTRANSPARENT only passes a press to windows of
//! the same thread, never to the app behind.
//!
//! macOS: the same loop flips the same switch (the window's ignoresMouseEvents), so the empty
//! parts of the box let clicks through there too. There is no hook (a press that comes in the
//! same frame as the cursor can land behind) and no way to see a file drag coming, so a file
//! dragged over the box lands when it reaches the mascot as drawn (that takes the mouse) and
//! passes through beside it. While the user drags the mascot, the switch is left as it is.
//! The cursor comes from AppKit scaled by the main screen, the window by its own screen, so the
//! cursor is put into the window's scale first (`cursor_in_window_scale`).
//!
//! Elsewhere (Linux) the switch is left alone; the page ignores clicks off the mascot.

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

/// What the hook needs to know, kept fresh by the cursor loop. Physical pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Geom {
    /// The mascot window.
    pub hwnd: isize,
    /// The corner of the mascot's box on screen, and the window's scale.
    pub box_x: f64,
    pub box_y: f64,
    pub scale: f64,
    /// The window on screen (physical pixels): a point outside it is never ours.
    pub win_x: f64,
    pub win_y: f64,
    pub win_w: f64,
    pub win_h: f64,
    /// What the stage shows, and the open cards and other parts in it (window, logical pixels).
    pub stage: Stage,
    pub parts: Vec<[f64; 4]>,
    /// The window takes the mouse already.
    pub taking: bool,
}

/// Is the point (`x`, `y`) on screen (physical pixels) somewhere the window takes the mouse:
/// the mascot as drawn, an open card, or anywhere while the stage is full? The same places as
/// the cursor loop (see `takes_mouse`). In the box but off the mascot is not: a click there
/// goes to the window behind. Only arithmetic, for the hook.
pub fn on_target(g: &Geom, mask: Option<&Mask>, x: i32, y: i32) -> bool {
    if g.scale <= 0.0 {
        return false;
    }
    let (x, y) = (x as f64, y as f64);
    // The quick way out for almost every move on the screen.
    if x < g.win_x || y < g.win_y || x >= g.win_x + g.win_w || y >= g.win_y + g.win_h {
        return false;
    }
    if g.stage == Stage::Full {
        return true;
    }
    if g.stage == Stage::Parts {
        // As the cursor loop: one pixel of slack around each part.
        let (wx, wy) = ((x - g.win_x) / g.scale, (y - g.win_y) / g.scale);
        if g.parts.iter().any(|r| wx >= r[0] - 1.0 && wy >= r[1] - 1.0 && wx < r[0] + r[2] + 1.0 && wy < r[1] + r[3] + 1.0) {
            return true;
        }
    }
    let (lx, ly) = ((x - g.box_x) / g.scale, (y - g.box_y) / g.scale);
    if !(0.0..BOX_W).contains(&lx) || !(0.0..BOX_H).contains(&ly) {
        return false;
    }
    mask.map_or(true, |m| m.hit(lx, ly))
}

/// The hidden `pressHook` setting: "off" is the kill switch, anything else leaves the hook on.
pub fn hook_on(setting: &str) -> bool {
    !setting.trim().eq_ignore_ascii_case("off")
}

/// What the hook sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEvent {
    /// The cursor moved. `button_held`: a mouse button is down (someone is dragging something).
    Move { button_held: bool },
    /// The left or right button came down. Other buttons are never looked at.
    Press,
}

/// Should the hook make the window take the mouse now? Only when the cursor comes onto the
/// mascot or a card (`on_target`) while the window still lets the mouse through. Never while a
/// button is held on a move (a drag from elsewhere passing over keeps going where it goes, as
/// with the cursor loop), never where another window of this app lies over the mascot's window
/// at that point (`covered`: the music player, Settings, a screenshot overlay), and never with
/// the hook turned off. Leaving is the loop's: this never lets go.
///
/// Which of our windows is in front does not matter: up to 0.4.3 the hook kept out whenever
/// one was (the music player takes the focus when it opens), so a right click that came onto
/// the mascot at once went to the app behind and the player stayed open. The cursor loop never
/// looked at that, and now the hook does not either; it looks only at what covers the point.
pub fn should_take(on: bool, ev: MouseEvent, g: &Geom, on_target: bool, covered: bool) -> bool {
    if !on || g.taking || !on_target || covered {
        return false;
    }
    !matches!(ev, MouseEvent::Move { button_held: true })
}

/// A window above the mascot's window, as the hook finds it going up the z-order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Above {
    /// It belongs to this app.
    pub ours: bool,
    pub visible: bool,
    /// It lets the mouse through (WS_EX_TRANSPARENT).
    pub click_through: bool,
    /// Left, top, right, bottom on screen (physical pixels; right and bottom are outside).
    pub rect: [i32; 4],
}

/// Does one of our own windows lie over the point (`x`, `y`), above the mascot's window? A
/// press there goes to that window (the player, Settings), so the mascot's window must not
/// take the mouse for it. Windows of other apps do not count: the cursor loop does not look at
/// them either, and a window above ours gets the press whatever the hook does.
pub fn covered(above: impl IntoIterator<Item = Above>, x: i32, y: i32) -> bool {
    above
        .into_iter()
        .any(|w| w.ours && w.visible && !w.click_through && x >= w.rect[0] && y >= w.rect[1] && x < w.rect[2] && y < w.rect[3])
}

/// The loop's own look at the cursor can be older than the hook's take (the cursor jumped onto
/// the mascot after the loop read it). So in the tick the hook took the mouse the loop keeps it,
/// and lets go only from the next look on, if the cursor has left by then.
pub fn loop_takes(want: bool, hooked: bool) -> bool {
    want || hooked
}

/// The kill switch, as the hook reads it (kept fresh by the cursor loop).
static HOOK_ON: AtomicBool = AtomicBool::new(true);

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

/// The loop switches the window between taking the mouse and letting it through here.
const SWITCHES: bool = cfg!(any(windows, target_os = "macos"));

/// The user is dragging the mascot right now (from the page's word until the drop is told).
fn dragging_mascot(app: &AppHandle) -> bool {
    hit_state(app).is_some_and(|s| s.drag.lock().map(|d| d.is_some()).unwrap_or(false))
}

/// A cursor position that is physical pixels at the main screen's scale (`main`), as AppKit
/// gives it, in physical pixels at the window's scale (`window`), as its position is given.
/// Both are logical points times a scale, so one divide and one multiply.
pub fn cursor_in_window_scale(x: f64, y: f64, main: f64, window: f64) -> (f64, f64) {
    if main <= 0.0 || window <= 0.0 || main == window {
        return (x, y);
    }
    (x / main * window, y / main * window)
}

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
        // macOS: the main screen's scale, looked up about once a second (it rarely changes).
        let mut main_scale: Option<f64> = None;
        let mut ticks: u32 = 0;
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
                HOOK_ON.store(hook_on(&cfg.press_hook), Ordering::Relaxed);
            }
            let Some(win) = pet(&app) else { continue };
            let (Ok(c), Ok(w), Some(b), Ok(f)) = (app.cursor_position(), win.outer_position(), feeding::box_position(&app, &win), win.scale_factor()) else { continue };
            ticks = ticks.wrapping_add(1);
            if cfg!(target_os = "macos") && (main_scale.is_none() || ticks % 60 == 0) {
                main_scale = app.primary_monitor().ok().flatten().map(|m| m.scale_factor());
            }
            let c = match main_scale {
                Some(main) if cfg!(target_os = "macos") => {
                    let (x, y) = cursor_in_window_scale(c.x, c.y, main, f);
                    tauri::PhysicalPosition::new(x, y)
                }
                _ => c,
            };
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
                // macOS does not say whether a button is held, but the user's own drag of the
                // mascot is known: the switch stays as it is until the drop.
                button_down: button_down() || (cfg!(target_os = "macos") && dragging_mascot(&app)),
                taking,
            };
            let hooked = TAKEN_BY_HOOK.swap(false, Ordering::SeqCst);
            if hooked && !taking {
                // The hook made the window take the mouse (the cursor came onto the mascot or
                // a card). Tell the window layer too, so its own record of the switch agrees.
                if win.set_ignore_cursor_events(false).is_ok() {
                    taking = true;
                }
            }
            let look = Look { taking, ..look };
            let want = loop_takes(takes_mouse(look), hooked);
            if SWITCHES && want != taking && win.set_ignore_cursor_events(!want).is_ok() {
                taking = want;
            }
            // Only Windows has the hook that reads this, and only Windows windows have an hwnd.
            #[cfg(windows)]
            if let (Ok(mut g), Ok(hwnd), Ok(size)) = (GEOM.lock(), win.hwnd(), win.outer_size()) {
                let fresh = Geom {
                    hwnd: hwnd.0 as isize,
                    box_x: b.0 as f64,
                    box_y: b.1 as f64,
                    scale: f,
                    win_x: w.x as f64,
                    win_y: w.y as f64,
                    win_w: size.width as f64,
                    win_h: size.height as f64,
                    stage,
                    parts: Vec::new(),
                    taking,
                };
                // The list of parts is reused, so the copy the hook reads stays one allocation.
                let mut keep = g.take().map(|old| old.parts).unwrap_or_default();
                keep.clear();
                keep.extend_from_slice(&parts);
                *g = Some(Geom { parts: keep, ..fresh });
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

/// Windows: the hook. Its own thread runs a message loop, as low-level hooks need.
#[cfg(windows)]
mod press_hook {
    use super::{APP, Above, GEOM, HOOK_ON, MouseEvent, TAKEN_BY_HOOK, covered, hit_state, on_target, should_take};
    use std::sync::atomic::Ordering;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GW_HWNDPREV, GWL_EXSTYLE, GetMessageW, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, HC_ACTION,
        IsWindowVisible, MSG, MSLLHOOKSTRUCT, SetWindowLongPtrW, SetWindowsHookExW, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_RBUTTONDOWN,
        WS_EX_LAYERED, WS_EX_TRANSPARENT,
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

    /// Every mouse event on the system passes here, and every one is passed on unchanged. Only
    /// a move or a left or right press is looked at, and only its point.
    unsafe extern "system" fn on_mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        let msg = w.0 as u32;
        if code == HC_ACTION as i32 && (msg == WM_MOUSEMOVE || msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN) && HOOK_ON.load(Ordering::Relaxed) {
            // SAFETY: for WH_MOUSE_LL with HC_ACTION, l points to an MSLLHOOKSTRUCT.
            let pt = unsafe { (*(l.0 as *const MSLLHOOKSTRUCT)).pt };
            look(msg == WM_MOUSEMOVE, pt.x, pt.y);
        }
        // SAFETY: passes the event on, as every hook must.
        unsafe { CallNextHookEx(None, code, w, l) }
    }

    /// Runs on every move, so: try_lock only (never wait), no allocation, nothing logged, and
    /// out at once for a point outside the window. A busy lock just skips this event; the next
    /// move, or the cursor loop, catches up.
    fn look(moved: bool, x: i32, y: i32) {
        let Ok(mut guard) = GEOM.try_lock() else { return };
        let Some(g) = guard.as_mut() else { return };
        if g.taking {
            return;
        }
        let Some(app) = APP.get() else { return };
        let Some(st) = hit_state(app) else { return };
        let hit = match st.mask.try_lock() {
            Ok(mask) => on_target(g, mask.as_ref(), x, y),
            Err(_) => return,
        };
        if !hit {
            return;
        }
        let pet = HWND(g.hwnd as _);
        let ev = if moved { MouseEvent::Move { button_held: button_held() } } else { MouseEvent::Press };
        if !should_take(true, ev, g, hit, covered(windows_above(pet), x, y)) {
            return;
        }
        // SAFETY: reads and changes the extended style of our own window: both styles that let
        // the mouse through go, as the window layer clears them when the window takes the mouse.
        // Once per arrival: `taking` is set below, so the next moves stop above.
        unsafe {
            let ex = GetWindowLongPtrW(pet, GWL_EXSTYLE);
            let through = (WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) as isize;
            if ex & through != 0 {
                SetWindowLongPtrW(pet, GWL_EXSTYLE, ex & !through);
            }
        }
        g.taking = true;
        TAKEN_BY_HOOK.store(true, Ordering::SeqCst);
    }

    /// A left or right button is down (a drag from somewhere else passing over).
    fn button_held() -> bool {
        // SAFETY: plain reads of the buttons' state.
        unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 || (GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0 }
    }

    /// The most windows looked at above the mascot's. Topmost windows come first in the
    /// z-order, so the few that can lie over it are near; this only bounds the walk.
    const MAX_ABOVE: usize = 128;

    /// The top-level windows above the mascot's window, nearest first. Only reads that send no
    /// message to any window (a hook must never wait on another thread), and only once per
    /// arrival on the mascot, not on every move.
    fn windows_above(pet: HWND) -> impl Iterator<Item = Above> {
        let me = std::process::id();
        let mut at = pet;
        std::iter::from_fn(move || {
            // SAFETY: plain reads of the z-order and of a window's owner, style and rectangle.
            unsafe {
                at = GetWindow(at, GW_HWNDPREV).ok().filter(|h| !h.0.is_null())?;
                let mut pid = 0u32;
                GetWindowThreadProcessId(at, Some(&mut pid));
                let ours = pid == me;
                let mut r = RECT::default();
                let rect = if ours && GetWindowRect(at, &mut r).is_ok() { [r.left, r.top, r.right, r.bottom] } else { [0; 4] };
                Some(Above {
                    ours,
                    visible: ours && IsWindowVisible(at).as_bool(),
                    click_through: ours && GetWindowLongPtrW(at, GWL_EXSTYLE) & WS_EX_TRANSPARENT.0 as isize != 0,
                    rect,
                })
            }
        })
        .take(MAX_ABOVE)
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

    /// A window at (825, 112.5) on a 125% screen, 460 by 580 logical (575 by 725 physical);
    /// the mascot's box at 140, 310 in it, so at (1000, 500) on screen. Box stage.
    fn geom() -> Geom {
        Geom {
            hwnd: 1,
            box_x: 1000.0,
            box_y: 500.0,
            scale: 1.25,
            win_x: 825.0,
            win_y: 112.5,
            win_w: 575.0,
            win_h: 725.0,
            stage: Stage::Box,
            parts: Vec::new(),
            taking: false,
        }
    }

    /// A point given in the window's logical pixels, on screen.
    fn at(lx: f64, ly: f64) -> (i32, i32) {
        ((825.0 + lx * 1.25) as i32, (112.5 + ly * 1.25) as i32)
    }

    #[test]
    fn the_hook_counts_only_the_mascot_as_drawn_in_the_box() {
        let (g, m) = (geom(), block());
        // On the block: (30, 20) in the box is (1037.5, 525) on screen.
        assert!(on_target(&g, Some(&m), 1037, 525));
        // In the box but beside the mascot: a click there goes to the window behind.
        assert!(!on_target(&g, Some(&m), 1005, 505));
        // Outside the box, and outside the window altogether (the quick way out).
        assert!(!on_target(&g, Some(&m), 990, 525));
        assert!(!on_target(&g, Some(&m), 100, 100));
        assert!(!on_target(&g, Some(&m), 825 + 575, 525));
        // Before the page has sent a mask, the whole box counts (as for the cursor loop).
        assert!(on_target(&g, None, 1005, 505));
        // A broken scale never matches.
        assert!(!on_target(&Geom { scale: 0.0, ..geom() }, None, 1005, 505));
    }

    #[test]
    fn the_hook_counts_open_cards_and_the_full_stage() {
        let m = block();
        // A card at 120..340 by 40..200 in the window.
        let g = Geom { stage: Stage::Parts, parts: vec![[120.0, 40.0, 220.0, 160.0]], ..geom() };
        // A button near the card's lower left corner ("Not now"), and the middle of the card.
        let (x, y) = at(150.0, 185.0);
        assert!(on_target(&g, Some(&m), x, y));
        let (x, y) = at(230.0, 120.0);
        assert!(on_target(&g, Some(&m), x, y));
        // Beside the card and below it: not ours.
        let (x, y) = at(60.0, 120.0);
        assert!(!on_target(&g, Some(&m), x, y));
        let (x, y) = at(230.0, 230.0);
        assert!(!on_target(&g, Some(&m), x, y));
        // The mascot still counts while a card is open.
        assert!(on_target(&g, Some(&m), 1037, 525));
        // Cards count only on the parts stage.
        let (x, y) = at(230.0, 120.0);
        assert!(!on_target(&Geom { stage: Stage::Box, ..g.clone() }, Some(&m), x, y));
        // The full stage takes every point in the window, and nothing outside it.
        let full = Geom { stage: Stage::Full, ..g };
        assert!(on_target(&full, Some(&m), x, y));
        assert!(!on_target(&full, Some(&m), 800, 100));
    }

    #[test]
    fn the_cursor_coming_onto_the_mascot_or_a_card_takes_the_mouse_once() {
        let g = geom();
        let still = MouseEvent::Move { button_held: false };
        // Enter: a move onto the mascot, and a press that lands there at once.
        assert!(should_take(true, still, &g, true, false));
        assert!(should_take(true, MouseEvent::Press, &g, true, false));
        // Once taken, the next moves on the mascot do nothing more.
        assert!(!should_take(true, still, &Geom { taking: true, ..geom() }, true, false));
        // Off the mascot: nothing (the window keeps letting the mouse through).
        assert!(!should_take(true, still, &g, false, false));
        // A drag from somewhere else passing over keeps going where it goes...
        assert!(!should_take(true, MouseEvent::Move { button_held: true }, &g, true, false));
        // ...but a press on the mascot is still the user's.
        assert!(should_take(true, MouseEvent::Press, &g, true, false));
        // One of our windows over the point, or the kill switch: keep out.
        assert!(!should_take(true, still, &g, true, true));
        assert!(!should_take(true, MouseEvent::Press, &g, true, true));
        assert!(!should_take(false, still, &g, true, false));
        assert!(!should_take(false, MouseEvent::Press, &g, true, false));
    }

    fn above(ours: bool, rect: [i32; 4]) -> Above {
        Above { ours, visible: true, click_through: false, rect }
    }

    #[test]
    fn a_right_click_on_the_mascot_with_the_player_open_goes_to_the_mascot() {
        // The mascot at (1037, 525). The music player beside it, above in the z-order (and
        // in front, with the focus): it does not cover the point, so the hook takes the mouse
        // and the right click reaches the mascot, which closes the player.
        let player = above(true, [1200, 100, 1665, 750]);
        let hit = !covered([player], 1037, 525);
        assert!(hit && should_take(true, MouseEvent::Move { button_held: false }, &geom(), true, !hit));
        assert!(should_take(true, MouseEvent::Press, &geom(), true, covered([player], 1037, 525)));
        // A click on the player itself, where it lies over the mascot's window: the player's.
        assert!(covered([player], 1210, 525));
        assert!(!should_take(true, MouseEvent::Press, &geom(), true, covered([player], 1210, 525)));
    }

    #[test]
    fn only_our_own_shown_windows_that_take_the_mouse_cover_the_mascot() {
        let r = [1000, 500, 1100, 600];
        assert!(covered([above(true, r)], 1050, 550));
        // Edges: left and top inside, right and bottom outside.
        assert!(covered([above(true, r)], 1000, 500));
        assert!(!covered([above(true, r)], 1100, 550) && !covered([above(true, r)], 1050, 600));
        // Another app's window: not ours to judge (the loop does not either).
        assert!(!covered([above(false, r)], 1050, 550));
        // Hidden, or letting the mouse through: does not cover.
        assert!(!covered([Above { visible: false, ..above(true, r) }], 1050, 550));
        assert!(!covered([Above { click_through: true, ..above(true, r) }], 1050, 550));
        // Nothing above, and the first of several that covers.
        assert!(!covered([], 1050, 550));
        assert!(covered([above(false, r), above(true, [0, 0, 10, 10]), above(true, r)], 1050, 550));
    }

    #[test]
    fn leaving_is_the_loops_and_waits_one_look_after_the_hook_took() {
        // The loop wants the mouse: it takes it.
        assert!(loop_takes(true, false));
        // The cursor left and the hook did nothing: the loop lets go (the leave).
        assert!(!loop_takes(false, false));
        // In the tick the hook took, the loop's older look cannot let go...
        assert!(loop_takes(false, true));
        // ...and on its next look, with the cursor gone, it does.
        assert!(!loop_takes(false, false));
    }

    #[test]
    fn the_hidden_setting_only_turns_the_hook_off() {
        assert!(hook_on(""));
        assert!(hook_on("take"));
        assert!(hook_on("resend")); // the old 0.4.2 value: no longer special
        assert!(!hook_on("off"));
        assert!(!hook_on(" OFF "));
        let cfg: crate::config::Config = serde_json::from_str(r#"{"pressHook":"off"}"#).unwrap();
        assert!(!hook_on(&cfg.press_hook));
        let old: crate::config::Config = serde_json::from_str("{}").unwrap();
        assert!(hook_on(&old.press_hook));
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

    #[test]
    fn the_cursor_is_put_in_the_windows_scale() {
        // Same scale: as it is.
        assert_eq!(cursor_in_window_scale(300.0, 200.0, 2.0, 2.0), (300.0, 200.0));
        // Main screen at 2x, the mascot on a 1x screen: the point at 1200, 400 is 600, 200.
        assert_eq!(cursor_in_window_scale(1200.0, 400.0, 2.0, 1.0), (600.0, 200.0));
        // And the other way round.
        assert_eq!(cursor_in_window_scale(600.0, 200.0, 1.0, 2.0), (1200.0, 400.0));
        // A scale that makes no sense changes nothing.
        assert_eq!(cursor_in_window_scale(5.0, 6.0, 0.0, 2.0), (5.0, 6.0));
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
