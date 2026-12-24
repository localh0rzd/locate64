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

/// How many times [`show_over`] looks for the window's OS window, 10 ms apart.
const PLACE_ATTEMPTS: u32 = 50;

/// How a window shown with [`show_over`] stands to the window it opens over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// A dialog of `parent`: centred over it every time it is shown, and owned by it
    /// (Windows), so it stays in front of `parent`, cannot fall behind it and goes
    /// with it when `parent` is minimised.
    Owned,
    /// A window of its own (Settings over the search window): centred over `parent`
    /// the first time it is shown, then left where the user puts it; not owned.
    FirstTime,
    /// A window of its own that is made anew each time it is opened (an Error
    /// list): centred over `parent` now; not owned. For a new window only.
    New,
}

/// Places the just-shown `child` over `parent` (see [`Over`]) and brings it to the
/// front with keyboard focus. Without a position Windows opens a new window at its
/// default cascade spot near the top-left corner of the screen, far from the window
/// that asked for it.
///
/// The OS window of a window only exists a few event-loop turns after `show()`, so
/// this retries until it does. Best effort: a `parent` that is gone still gets
/// `child` to the front, just not moved. Off Windows the outer rectangle mixes
/// Slint's outer position with its inner size, and on Wayland the position is
/// meaningless; there is no owner either.
pub fn show_over<C, P>(child: &C, parent: &P, how: Over)
where
    C: slint::ComponentHandle + 'static,
    P: slint::ComponentHandle + 'static,
{
    attempt(child.as_weak(), parent.as_weak(), how, PLACE_ATTEMPTS);
}

fn attempt<C, P>(child: slint::Weak<C>, parent: slint::Weak<P>, how: Over, attempts_left: u32)
where
    C: slint::ComponentHandle + 'static,
    P: slint::ComponentHandle + 'static,
{
    // A real Timer, not the crate's `Clock`: this waits on a real OS window, which
    // no manual clock can advance.
    slint::Timer::single_shot(std::time::Duration::from_millis(10), move || {
        let Some(window) = child.upgrade() else {
            return;
        };
        // Answered or closed meanwhile: never move or activate it.
        if !window.window().is_visible() {
            return;
        }
        let parent_ui = parent.upgrade();
        let parent_window = parent_ui.as_ref().map(|p| p.window());
        let ready = match how {
            Over::Owned => {
                if let Some(p) = parent_window {
                    set_owner(window.window(), p);
                }
                centre_over(window.window(), parent_window)
            }
            Over::New => centre_over(window.window(), parent_window),
            Over::FirstTime => {
                let first = PLACED.with(|placed| {
                    !placed
                        .borrow()
                        .contains(&crate::desktop::native_window_handle(window.window()))
                });
                let ready = centre_over(window.window(), parent_window.filter(|_| first));
                if ready {
                    PLACED.with(|placed| {
                        placed
                            .borrow_mut()
                            .push(crate::desktop::native_window_handle(window.window()))
                    });
                }
                ready
            }
        };
        if ready {
            return;
        }
        if attempts_left > 1 {
            attempt(child, parent, how, attempts_left - 1);
        } else {
            tracing::warn!("the window's OS window never appeared; it stays where the OS put it");
        }
    });
}

thread_local! {
    /// The OS windows [`Over::FirstTime`] has placed already (Slint keeps a hidden
    /// window's OS window, so a reopened Settings keeps the spot the user left it at).
    static PLACED: std::cell::RefCell<Vec<isize>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Makes `parent` the owner of `child` (Windows): an owned window is always in
/// front of its owner and is minimised and restored with it.
#[cfg(windows)]
fn set_owner(child: &slint::Window, parent: &slint::Window) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GWLP_HWNDPARENT, SetWindowLongPtrW};
    let child = crate::desktop::native_window_handle(child);
    let parent = crate::desktop::native_window_handle(parent);
    if child != 0 && parent != 0 && child != parent {
        // SAFETY: plain FFI; stale handles only make the call fail.
        unsafe { SetWindowLongPtrW(child as _, GWLP_HWNDPARENT, parent) };
    }
}

#[cfg(not(windows))]
fn set_owner(_child: &slint::Window, _parent: &slint::Window) {}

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

/// Brings an already open `window` to the front with keyboard focus, from a
/// minimised state too. On Wayland only the compositor can do that.
pub fn raise(window: &slint::Window) {
    window.set_minimized(false);
    #[cfg(windows)]
    bring_to_front(window);
    #[cfg(not(windows))]
    {
        use slint::winit_030::WinitWindowAccessor;
        window.with_winit_window(|w| w.focus_window());
    }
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
