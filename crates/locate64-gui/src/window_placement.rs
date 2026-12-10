//! Where a dialog opens: centred over the search window, kept on the
//! monitor's work area, in front with keyboard focus.

use slint::{PhysicalPosition, PhysicalSize};

/// A window's outer rectangle (frame and title bar included) in physical
/// pixels, or a monitor's work area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub origin: PhysicalPosition,
    pub size: PhysicalSize,
}

impl Rect {
    fn right(&self) -> i32 {
        self.origin.x + self.size.width as i32
    }
    fn bottom(&self) -> i32 {
        self.origin.y + self.size.height as i32
    }
}

/// The outer position that centres a child of outer size `child` over
/// `parent`, kept inside `screen` (the work area) when it fits; a child
/// larger than the screen goes to the screen's top-left corner. With no
/// `screen` the centred position is kept.
pub fn centred_position(
    parent: Rect,
    child: PhysicalSize,
    screen: Option<Rect>,
) -> PhysicalPosition {
    let mut x = parent.origin.x + (parent.size.width as i32 - child.width as i32) / 2;
    let mut y = parent.origin.y + (parent.size.height as i32 - child.height as i32) / 2;
    if let Some(s) = screen {
        x = x.min(s.right() - child.width as i32).max(s.origin.x);
        y = y.min(s.bottom() - child.height as i32).max(s.origin.y);
    }
    PhysicalPosition::new(x, y)
}

/// Brings `child` to the front with keyboard focus and, when `parent` can be
/// measured, moves it to the centre of `parent`, clamped to the work area of
/// the monitor `parent` is on. Returns false, doing nothing, while `child`
/// cannot be measured yet (its OS window is not created).
pub fn centre_over(child: &slint::Window, parent: Option<&slint::Window>) -> bool {
    let Some(child_rect) = outer_rect(child) else {
        return false;
    };
    if child_rect.size.width == 0 || child_rect.size.height == 0 {
        return false;
    }
    if let Some(parent) = parent
        && let Some(parent_rect) = outer_rect(parent)
    {
        let position = centred_position(parent_rect, child_rect.size, work_area(parent));
        child.set_position(position);
    }
    bring_to_front(child);
    true
}

/// A Win32 `RECT` as a [`Rect`].
#[cfg(windows)]
fn rect_from(r: windows_sys::Win32::Foundation::RECT) -> Rect {
    Rect {
        origin: PhysicalPosition::new(r.left, r.top),
        size: PhysicalSize::new(
            (r.right - r.left).max(0) as u32,
            (r.bottom - r.top).max(0) as u32,
        ),
    }
}

/// The outer rectangle of `window`. Windows asks the OS (Slint's `size()`
/// is the inner size, and right after `show()` not yet at the final scale);
/// elsewhere Slint's outer position and inner size stand in, which mixes
/// the two (off by the frame), and on Wayland the position means nothing.
#[cfg(windows)]
fn outer_rect(window: &slint::Window) -> Option<Rect> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let hwnd = crate::desktop::native_window_handle(window);
    if hwnd == 0 {
        return None;
    }
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: plain FFI; `r` is a valid out pointer and a stale `hwnd` only makes the call fail.
    if unsafe { GetWindowRect(hwnd as _, &mut r) } == 0 {
        return None;
    }
    Some(rect_from(r))
}

#[cfg(not(windows))]
fn outer_rect(window: &slint::Window) -> Option<Rect> {
    Some(Rect {
        origin: window.position(),
        size: window.size(),
    })
}

/// The work area of the monitor nearest `window` (Windows).
#[cfg(windows)]
pub(crate) fn work_area(window: &slint::Window) -> Option<Rect> {
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    let hwnd = crate::desktop::native_window_handle(window);
    if hwnd == 0 {
        return None;
    }
    // SAFETY: an all-zero MONITORINFO is valid plain data; `cbSize` is set next.
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    // SAFETY: plain FFI; the default flag always yields a monitor.
    let monitor = unsafe { MonitorFromWindow(hwnd as _, MONITOR_DEFAULTTONEAREST) };
    // SAFETY: `info` is a valid out pointer with `cbSize` set.
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    Some(rect_from(info.rcWork))
}

/// No monitor query off Windows: the position is not clamped.
#[cfg(not(windows))]
fn work_area(_window: &slint::Window) -> Option<Rect> {
    None
}

/// Brings `window` to the front with keyboard focus (Windows).
#[cfg(windows)]
fn bring_to_front(window: &slint::Window) {
    use windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
    let hwnd = crate::desktop::native_window_handle(window);
    if hwnd != 0 {
        // SAFETY: plain FFI; a stale `hwnd` only makes the call fail.
        unsafe { SetForegroundWindow(hwnd as _) };
    }
}

#[cfg(not(windows))]
fn bring_to_front(_window: &slint::Window) {}
