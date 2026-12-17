//! Seconds since the last keyboard or mouse input anywhere on the system.
//! Used to let the mascot nap after 10 minutes away. No extra crates: one OS call each.

#[cfg(windows)]
pub fn idle_seconds() -> Option<u64> {
    #[repr(C)]
    struct LastInputInfo {
        cb_size: u32,
        dw_time: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetLastInputInfo(plii: *mut LastInputInfo) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTickCount() -> u32;
    }
    let mut info = LastInputInfo { cb_size: std::mem::size_of::<LastInputInfo>() as u32, dw_time: 0 };
    // SAFETY: `info` is a valid, correctly sized LASTINPUTINFO for the call.
    let ok = unsafe { GetLastInputInfo(&mut info) };
    if ok == 0 {
        return None;
    }
    // SAFETY: GetTickCount has no preconditions.
    let now = unsafe { GetTickCount() };
    Some(u64::from(now.wrapping_sub(info.dw_time)) / 1000)
}

#[cfg(target_os = "macos")]
pub fn idle_seconds() -> Option<u64> {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state_id: i32, event_type: u32) -> f64;
    }
    // kCGEventSourceStateCombinedSessionState = 0, kCGAnyInputEventType = ~0
    // SAFETY: plain C call with constant arguments.
    let secs = unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) };
    if secs.is_finite() && secs >= 0.0 { Some(secs as u64) } else { None }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn idle_seconds() -> Option<u64> {
    None
}

/// A full-screen app, a game or a presentation is in front: nothing should interrupt it.
/// Windows only (the shell knows); elsewhere it says no.
#[cfg(windows)]
pub fn presenting() -> bool {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHQueryUserNotificationState(state: *mut i32) -> i32;
    }
    let mut s = 0i32;
    // SAFETY: `s` is a valid out pointer for the call.
    let hr = unsafe { SHQueryUserNotificationState(&mut s) };
    // 2 busy (full screen), 3 Direct3D full screen, 4 presentation mode.
    hr >= 0 && matches!(s, 2..=4)
}

#[cfg(not(windows))]
pub fn presenting() -> bool {
    false
}
