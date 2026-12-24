//! How big a window opens: its default, capped at 90% of the work area; the
//! size it was left at, unless that is below what its layout needs; and the
//! file that remembers sizes (`window-sizes.json` next to the config file).

use crate::fsio::write_atomic;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A window's inner size in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const fn new(width: f32, height: f32) -> Size {
        Size { width, height }
    }
}

/// The share of the work area a window may open at.
const WORK_AREA_SHARE: f32 = 0.9;

/// The size a window opens at: `stored` when it is at least `minimum` in both
/// directions, else `default`; then capped at 90% of `work_area` (when known),
/// but never below `minimum`.
pub fn initial_size(
    default: Size,
    minimum: Size,
    stored: Option<Size>,
    work_area: Option<Size>,
) -> Size {
    let wanted = match stored {
        Some(s) if s.width >= minimum.width && s.height >= minimum.height => s,
        _ => default,
    };
    match work_area {
        Some(area) => Size::new(
            wanted
                .width
                .min(area.width * WORK_AREA_SHARE)
                .max(minimum.width),
            wanted
                .height
                .min(area.height * WORK_AREA_SHARE)
                .max(minimum.height),
        ),
        None => wanted,
    }
}

/// The remembered sizes, by window name.
#[derive(Clone, Debug)]
pub struct WindowSizes {
    path: PathBuf,
}

impl WindowSizes {
    /// The `window-sizes.json` in `config_dir`, the directory of the config file.
    pub fn in_dir(config_dir: &Path) -> WindowSizes {
        WindowSizes {
            path: config_dir.join("window-sizes.json"),
        }
    }

    fn read(&self) -> BTreeMap<String, [f32; 2]> {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// The size stored for `window`; a missing or unreadable file is `None`.
    pub fn load(&self, window: &str) -> Option<Size> {
        let [width, height] = *self.read().get(window)?;
        (width.is_finite() && height.is_finite()).then(|| Size::new(width, height))
    }

    /// Stores `size` for `window`, keeping the other windows' sizes.
    pub fn store(&self, window: &str, size: Size) -> std::io::Result<()> {
        let mut all = self.read();
        all.insert(window.to_owned(), [size.width, size.height]);
        let text = serde_json::to_string(&all).map_err(std::io::Error::other)?;
        write_atomic(&self.path, text.as_bytes())
    }
}

/// A physical size at `scale` (physical pixels per logical pixel), in logical pixels.
pub fn to_logical(physical: (u32, u32), scale: f32) -> Size {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    Size::new(physical.0 as f32 / scale, physical.1 as f32 / scale)
}

/// What a window is doing: only a normal one (none of these) has a size worth remembering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowState {
    pub maximized: bool,
    pub fullscreen: bool,
    pub minimized: bool,
}

/// Stores the size of a window in `state`, `physical` pixels at `scale`, under `name` in
/// `config_dir`; a maximized, fullscreen or minimized window, or one with no size, is skipped.
/// A failure to write is only logged: the size is a nicety.
pub fn remember_state(
    config_dir: &Path,
    name: &str,
    state: WindowState,
    physical: (u32, u32),
    scale: f32,
) {
    if state.maximized || state.fullscreen || state.minimized || physical.0 == 0 || physical.1 == 0
    {
        return;
    }
    if let Err(e) = WindowSizes::in_dir(config_dir).store(name, to_logical(physical, scale)) {
        tracing::warn!("cannot remember the size of the {name} window: {e}");
    }
}

/// The size to shrink to when a window of `current` size is too big for `area`: `Some` only
/// when it has to shrink, and never to grow it.
pub fn shrunk_to_fit(current: Size, minimum: Size, area: Size) -> Option<Size> {
    let fit = initial_size(current, minimum, None, Some(area));
    let shrunk = Size::new(fit.width.min(current.width), fit.height.min(current.height));
    (shrunk != current).then_some(shrunk)
}

/// What a window's own layout says about its size, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// Its preferred size: where it opens when no size is remembered.
    pub default: Size,
    /// The smallest its layout allows.
    pub minimum: Size,
}

/// The [`Bounds`] of a Slint window component: it exports `default-width`, `default-height`,
/// `smallest-width` and `smallest-height`. The `.slint` file is the one place a default size is
/// written down.
#[macro_export]
macro_rules! window_bounds {
    ($ui:expr) => {
        $crate::window_size::Bounds {
            default: $crate::window_size::Size::new(
                $ui.get_default_width(),
                $ui.get_default_height(),
            ),
            minimum: $crate::window_size::Size::new(
                $ui.get_smallest_width(),
                $ui.get_smallest_height(),
            ),
        }
    };
}

/// A window that remembers the size it was left at.
#[derive(Clone, Copy, Debug)]
pub struct RememberedWindow {
    pub name: &'static str,
}

/// The search window.
pub const MAIN_WINDOW: RememberedWindow = RememberedWindow { name: "main" };
/// The Settings window.
pub const SETTINGS_WINDOW: RememberedWindow = RememberedWindow { name: "settings" };
/// The add-folder wizard of a Server.
pub const WIZARD_WINDOW: RememberedWindow = RememberedWindow { name: "wizard" };

/// An Error list window (every Database's opens at the same size).
pub const ERROR_LIST_WINDOW: RememberedWindow = RememberedWindow { name: "error-list" };

/// How often, and how many times, a new window is asked for its monitor.
const CAP_RETRY: std::time::Duration = std::time::Duration::from_millis(100);
const CAP_TRIES: u32 = 50;

thread_local! {
    /// The timers waiting for a window's monitor; a finished one is dropped at the next start.
    static CAP_TIMERS: std::cell::RefCell<Vec<std::rc::Rc<slint::Timer>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

impl RememberedWindow {
    /// Sets the size `ui` opens at: the remembered one, else `bounds.default`, with no cap and
    /// no wait, so the window does not jump on show. Call before `show` (or `run`). Then, once
    /// the window exists and knows its monitor (a new Wayland surface may need a moment), a
    /// window bigger than 90% of the monitor's work area shrinks to it.
    pub fn place<C: slint::ComponentHandle + 'static>(
        &self,
        ui: &C,
        bounds: Bounds,
        config_dir: &Path,
    ) {
        let stored = WindowSizes::in_dir(config_dir).load(self.name);
        let size = initial_size(bounds.default, bounds.minimum, stored, None);
        ui.window()
            .set_size(slint::LogicalSize::new(size.width, size.height));
        self.cap_when_known(ui, bounds.minimum);
    }

    fn cap_when_known<C: slint::ComponentHandle + 'static>(&self, ui: &C, minimum: Size) {
        let ui = ui.as_weak();
        let timer = std::rc::Rc::new(slint::Timer::default());
        let own = std::rc::Rc::downgrade(&timer);
        let mut tries = 0;
        timer.start(slint::TimerMode::Repeated, CAP_RETRY, move || {
            tries += 1;
            let mut done = tries >= CAP_TRIES;
            if let Some(ui) = ui.upgrade() {
                let window = ui.window();
                if let Some((physical, scale)) = monitor_area(window) {
                    done = true;
                    let current = to_logical((window.size().width, window.size().height), scale);
                    if let Some(fit) = shrunk_to_fit(current, minimum, to_logical(physical, scale))
                    {
                        window.set_size(slint::LogicalSize::new(fit.width, fit.height));
                    }
                }
            } else {
                done = true;
            }
            if done && let Some(timer) = own.upgrade() {
                timer.stop();
            }
        });
        CAP_TIMERS.with(|timers| {
            let mut timers = timers.borrow_mut();
            timers.retain(|t| t.running());
            timers.push(timer);
        });
    }

    /// Stores the current size of `window`, so [`place`](Self::place) gives it back.
    pub fn remember(&self, window: &slint::Window, config_dir: &Path) {
        let size = window.size();
        let state = WindowState {
            maximized: window.is_maximized(),
            fullscreen: window.is_fullscreen(),
            minimized: window.is_minimized(),
        };
        remember_state(
            config_dir,
            self.name,
            state,
            (size.width, size.height),
            window.scale_factor(),
        );
    }
}

/// The size in physical pixels of the work area of the monitor `window` is on, and that
/// monitor's scale factor from its DPI (Windows). `None` until the window has a handle.
#[cfg(windows)]
fn monitor_area(window: &slint::Window) -> Option<((u32, u32), f32)> {
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    let area = crate::window_placement::work_area(window)?;
    let hwnd = crate::desktop::native_window_handle(window);
    // SAFETY: plain FFI; a stale `hwnd` makes it return 0.
    let dpi = unsafe { GetDpiForWindow(hwnd as _) };
    (dpi != 0).then(|| ((area.size.width, area.size.height), dpi as f32 / 96.0))
}

/// The size in physical pixels of the monitor `window` is on (else the primary, else the first
/// one; winit has no work area) and its scale factor. `None` when the window is not a winit
/// one, has no OS window yet or no monitor is known yet: the caller asks again later.
#[cfg(not(windows))]
fn monitor_area(window: &slint::Window) -> Option<((u32, u32), f32)> {
    use slint::winit_030::WinitWindowAccessor;
    window
        .with_winit_window(|w| {
            w.current_monitor()
                .or_else(|| w.primary_monitor())
                .or_else(|| w.available_monitors().next())
                .map(|m| {
                    let size = m.size();
                    ((size.width, size.height), m.scale_factor() as f32)
                })
        })
        .flatten()
}
