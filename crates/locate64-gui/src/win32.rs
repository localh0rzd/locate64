//! Win32 helpers shared by the desktop integration (shell icons) and the
//! shell thumbnailer: COM scopes and interface pointers, GDI bitmaps, shell
//! path text.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, ReleaseDC,
};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};

/// Keeps COM initialised on this thread for the shell calls that need it.
pub(crate) struct ComScope(bool);

impl ComScope {
    pub(crate) fn enter() -> ComScope {
        // SAFETY: plain FFI; paired with `CoUninitialize` in `drop` when it succeeded.
        let hr = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
        // S_OK and S_FALSE both count a reference; a thread already in another
        // apartment model (RPC_E_CHANGED_MODE, negative) keeps what it has.
        ComScope(hr >= 0)
    }
}

impl Drop for ComScope {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful `CoInitializeEx` of `enter`.
            unsafe { CoUninitialize() };
        }
    }
}

/// An owned reference to a COM object, released on drop. Methods are called
/// through [`ComPtr::slot`].
pub(crate) struct ComPtr(*mut c_void);

impl ComPtr {
    /// Takes ownership of one reference (null is allowed and ignored on drop).
    pub(crate) fn new(raw: *mut c_void) -> ComPtr {
        ComPtr(raw)
    }

    pub(crate) fn as_ptr(&self) -> *mut c_void {
        self.0
    }

    pub(crate) fn is_null(&self) -> bool {
        self.0.is_null()
    }

    /// The function at vtable index `index` (IUnknown is 0..=2).
    ///
    /// # Safety
    /// `F` must be the `extern "system"` function type of that slot, and the
    /// pointer must be a live COM object.
    pub(crate) unsafe fn slot<F: Copy>(&self, index: usize) -> F {
        debug_assert_eq!(std::mem::size_of::<F>(), std::mem::size_of::<usize>());
        // SAFETY: a COM object's first field is its vtable (caller guarantees `F`).
        unsafe {
            let vtable = *(self.0 as *const *const usize);
            std::mem::transmute_copy::<usize, F>(&*vtable.add(index))
        }
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            type Release = unsafe extern "system" fn(*mut c_void) -> u32;
            // SAFETY: slot 2 of IUnknown is Release; balances the reference we own.
            unsafe { self.slot::<Release>(2)(self.0) };
        }
    }
}

/// Owns a GDI bitmap handle (from `GetIconInfo`, `IShellItemImageFactory::GetImage`, ...).
pub(crate) struct Bitmap(HBITMAP);

impl Bitmap {
    /// Takes ownership of `handle` (null is allowed and ignored on drop).
    pub(crate) fn new(handle: HBITMAP) -> Bitmap {
        Bitmap(handle)
    }

    pub(crate) fn handle(&self) -> HBITMAP {
        self.0
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle was handed to `new` as ours and is deleted once.
            unsafe { DeleteObject(self.0) };
        }
    }
}

/// Reads `bitmap` as top-down 32-bit BGRA, `width` x `height` pixels.
pub(crate) fn bitmap_bgra(bitmap: HBITMAP, width: i32, height: i32) -> Option<Vec<u8>> {
    // SAFETY: plain data.
    let mut header: BITMAPINFO = unsafe { std::mem::zeroed() };
    header.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        // SAFETY: BITMAPINFOHEADER is plain data.
        ..unsafe { std::mem::zeroed() }
    };
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    // SAFETY: the screen DC is released below; `pixels` holds width*height*4 bytes.
    let rows = unsafe {
        let dc = GetDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            pixels.as_mut_ptr().cast(),
            &mut header,
            DIB_RGB_COLORS,
        );
        ReleaseDC(null_mut(), dc);
        rows
    };
    (rows == height).then_some(pixels)
}

/// `(width, height, top-down BGRA)` of `bitmap`, or `None` when it cannot be
/// read or a side is over `max_side`.
pub(crate) fn bitmap_pixels(bitmap: HBITMAP, max_side: i32) -> Option<(i32, i32, Vec<u8>)> {
    // SAFETY: plain data.
    let mut bm: BITMAP = unsafe { std::mem::zeroed() };
    // SAFETY: `bm` is the BITMAP the call fills.
    let got = unsafe {
        GetObjectW(
            bitmap,
            std::mem::size_of::<BITMAP>() as i32,
            (&mut bm as *mut BITMAP).cast(),
        )
    };
    let (width, height) = (bm.bmWidth, bm.bmHeight);
    if got == 0 || width <= 0 || height <= 0 || width > max_side || height > max_side {
        return None;
    }
    Some((width, height, bitmap_bgra(bitmap, width, height)?))
}

/// The path as the shell wants it, UTF-16 without a terminator: backslash
/// separators (it does not always accept `/`), and no `\\?\` prefix
/// (`\\?\UNC\server` becomes `\\server`).
pub(crate) fn shell_text(path: &Path) -> Vec<u16> {
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .map(|c| {
            if c == u16::from(b'/') {
                u16::from(b'\\')
            } else {
                c
            }
        })
        .collect();
    let starts = |prefix: &str| {
        let p: Vec<u16> = prefix.encode_utf16().collect();
        wide.len() >= p.len()
            && String::from_utf16_lossy(&wide[..p.len()]).eq_ignore_ascii_case(prefix)
    };
    if starts("\\\\?\\UNC\\") {
        let mut out: Vec<u16> = "\\\\".encode_utf16().collect();
        out.extend_from_slice(&wide[8..]);
        out
    } else if starts("\\\\?\\")
        && wide.len() >= 6
        && char::from_u32(u32::from(wide[4])).is_some_and(|c| c.is_ascii_alphabetic())
        && wide[5] == u16::from(b':')
    {
        // Only a drive path (`\\?\C:\`): `\\?\Volume{..}` and the like stay as they are.
        wide[4..].to_vec()
    } else {
        wide
    }
}

/// [`shell_text`], NUL-terminated.
pub(crate) fn wide_path(path: &Path) -> Vec<u16> {
    let mut wide = shell_text(path);
    wide.push(0);
    wide
}

/// `text` as NUL-terminated UTF-16, for the `...W` calls.
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
