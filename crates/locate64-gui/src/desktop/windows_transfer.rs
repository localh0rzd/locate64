//! Windows "Copy as file" (the clipboard) and drag out (an OLE drag with the
//! shell's own data object). Both carry the files and, for text fields, the
//! paths as `CF_UNICODETEXT`. macOS is out of scope.
//!
//! Drag out passes no window to `SHDoDragDrop` (it accepts null and the shell
//! supplies its default drop source), so the platform trait needs no HWND.
//! Dropping the Hits back onto our own window is a harmless no-op.

use super::PlatformError;
use super::windows_handlers::data_object_for;
use crate::win32::{ComPtr, shell_text, wide};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{GlobalFree, HANDLE};
use windows_sys::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED_HGLOBAL};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::System::Ole::{
    CF_HDROP, CF_UNICODETEXT, DROPEFFECT_COPY, DROPEFFECT_LINK, OleInitialize, OleUninitialize,
};
use windows_sys::Win32::UI::Shell::SHDoDragDrop;

/// `DRAGDROP_S_CANCEL`: the drag ended without a drop.
const DRAGDROP_S_CANCEL: i32 = 0x0004_0101;
/// IDataObject vtable: IUnknown (0..=2), GetData, GetDataHere, QueryGetData,
/// GetCanonicalFormatEtc, then `SetData`.
const SET_DATA: usize = 7;

/// A `DROPFILES` block (a wide file list) for `paths`: the 20-byte header,
/// then each path NUL-terminated, then one more NUL.
pub(super) fn drop_files(paths: &[PathBuf]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&20u32.to_le_bytes()); // pFiles: offset of the list
    bytes.extend_from_slice(&[0; 8]); // pt
    bytes.extend_from_slice(&0u32.to_le_bytes()); // fNC
    bytes.extend_from_slice(&1u32.to_le_bytes()); // fWide
    for path in paths {
        for unit in shell_text(path).into_iter().chain([0]) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// The paths as UTF-16 text, one per line with CR LF, NUL-terminated. Built
/// from the path's own units, so an unpaired surrogate (valid in a Windows
/// path) is kept as it is.
pub(super) fn paths_text_units(paths: &[PathBuf]) -> Vec<u16> {
    let mut units = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        if i > 0 {
            units.extend([u16::from(b'\r'), u16::from(b'\n')]);
        }
        units.extend(shell_text(path));
    }
    units.push(0);
    units
}

fn paths_text(paths: &[PathBuf]) -> Vec<u8> {
    paths_text_units(paths)
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// A moveable global block holding `bytes`; the caller owns it.
fn global_block(bytes: &[u8]) -> Result<HANDLE, PlatformError> {
    // SAFETY: the block is written while locked; freed here on failure.
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if block.is_null() {
            return Err(PlatformError::Failed);
        }
        let dest = GlobalLock(block) as *mut u8;
        if dest.is_null() {
            GlobalFree(block);
            return Err(PlatformError::Failed);
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dest, bytes.len());
        GlobalUnlock(block);
        Ok(block)
    }
}

/// Replaces the clipboard's content with `formats` (format id, bytes).
///
/// Every block is allocated before the clipboard is emptied, so a failed
/// allocation leaves the user's clipboard untouched. If `SetClipboardData`
/// fails part way, the formats set before it stay on the (already emptied)
/// clipboard and the rest are missing; the error is returned.
pub(super) fn set_clipboard(formats: &[(u32, Vec<u8>)]) -> Result<(), PlatformError> {
    let mut blocks: Vec<(u32, HANDLE)> = Vec::new();
    for (format, bytes) in formats {
        match global_block(bytes) {
            Ok(block) => blocks.push((*format, block)),
            Err(e) => {
                for (_, block) in blocks {
                    // SAFETY: allocated above and not given to the clipboard.
                    unsafe { GlobalFree(block) };
                }
                return Err(e);
            }
        }
    }
    // SAFETY: each block is owned by the clipboard once set, or freed here.
    unsafe {
        // Another program may hold the clipboard for a moment.
        let mut opened = false;
        for _ in 0..50 {
            if OpenClipboard(null_mut()) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut result = if opened && EmptyClipboard() != 0 {
            Ok(())
        } else {
            Err(PlatformError::Failed)
        };
        for (format, block) in blocks {
            if result.is_ok() && !SetClipboardData(format, block).is_null() {
                continue;
            }
            result = Err(PlatformError::Failed);
            GlobalFree(block);
        }
        if opened {
            CloseClipboard();
        }
        result
    }
}

/// Puts the files (`CF_HDROP`), their paths as text, and the "Preferred
/// DropEffect" copy hint on the clipboard, so a paste copies.
pub(super) fn copy_files(paths: &[PathBuf]) -> Result<(), PlatformError> {
    if paths.is_empty() {
        return Err(PlatformError::Failed);
    }
    let name = wide("Preferred DropEffect");
    // SAFETY: plain FFI; `name` is NUL-terminated.
    let effect_format = unsafe { RegisterClipboardFormatW(name.as_ptr()) };
    set_clipboard(&[
        (CF_HDROP as u32, drop_files(paths)),
        (CF_UNICODETEXT as u32, paths_text(paths)),
        (effect_format, DROPEFFECT_COPY.to_le_bytes().to_vec()),
    ])
}

/// Starts an OLE drag of `paths` (shell data object, plus the paths as text)
/// and returns when it ends. Must run on the UI thread.
pub(super) fn start_drag(paths: &[PathBuf]) -> Result<(), PlatformError> {
    if paths.is_empty() {
        return Err(PlatformError::Failed);
    }
    // SAFETY: balanced below when it succeeded (S_FALSE: already initialised, still counted).
    let ole = unsafe { OleInitialize(null()) };
    if ole < 0 {
        return Err(PlatformError::Failed);
    }
    let result = drag(paths);
    // SAFETY: balances the successful `OleInitialize`.
    unsafe { OleUninitialize() };
    result
}

fn drag(paths: &[PathBuf]) -> Result<(), PlatformError> {
    let data = data_object_for(paths)?;
    add_text(&data, &paths_text(paths));
    let mut effect = 0u32;
    // SAFETY: `data` is live; a null window and drop source make the shell
    // use its default source and no drag-image owner.
    let hr = unsafe {
        SHDoDragDrop(
            null_mut(),
            data.as_ptr(),
            null_mut(),
            DROPEFFECT_COPY | DROPEFFECT_LINK,
            &mut effect,
        )
    };
    // DRAGDROP_S_DROP is a drop; DRAGDROP_S_CANCEL (the button already up, or Esc)
    // is no error, but it is logged so a drag that never started is not silent.
    if hr == DRAGDROP_S_CANCEL {
        tracing::info!("locate64-gui: the drag out ended without a drop (cancelled)");
    }
    if hr >= 0 {
        Ok(())
    } else {
        Err(PlatformError::Failed)
    }
}

/// Best effort: a data object that refuses extra formats still drags the files.
fn add_text(data: &ComPtr, bytes: &[u8]) {
    let Ok(block) = global_block(bytes) else {
        return;
    };
    let format = FORMATETC {
        cfFormat: CF_UNICODETEXT,
        ptd: null_mut(),
        dwAspect: DVASPECT_CONTENT,
        lindex: -1,
        tymed: TYMED_HGLOBAL as u32,
    };
    // SAFETY: zeroed STGMEDIUM is valid; the HGLOBAL variant is set below.
    let mut medium: STGMEDIUM = unsafe { std::mem::zeroed() };
    medium.tymed = TYMED_HGLOBAL as u32;
    medium.u.hGlobal = block;
    type SetData = unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *const FORMATETC,
        *const STGMEDIUM,
        i32,
    ) -> i32;
    // SAFETY: slot 7 of IDataObject is SetData; with fRelease the object takes the block on success.
    let hr = unsafe { data.slot::<SetData>(SET_DATA)(data.as_ptr(), &format, &medium, 1) };
    if hr < 0 {
        // SAFETY: the object did not take ownership.
        unsafe { GlobalFree(block) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(bytes: &[u8]) -> Vec<u16> {
        bytes
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect()
    }

    #[test]
    fn the_drop_block_is_a_wide_header_and_a_double_nul_list() {
        let block = drop_files(&[PathBuf::from("C:\\a\\1.txt"), PathBuf::from("C:/b/é.txt")]);
        assert_eq!(&block[..4], &20u32.to_le_bytes());
        assert_eq!(&block[16..20], &1u32.to_le_bytes(), "fWide");
        let list = String::from_utf16(&units(&block[20..])).unwrap();
        assert_eq!(list, "C:\\a\\1.txt\0C:\\b\\é.txt\0\0");
    }

    #[test]
    fn the_text_is_one_path_per_line_and_nul_terminated() {
        let text = paths_text(&[PathBuf::from("C:\\a"), PathBuf::from("C:\\b")]);
        assert_eq!(
            String::from_utf16(&units(&text)).unwrap(),
            "C:\\a\r\nC:\\b\0"
        );
    }

    #[test]
    fn nothing_is_copied_or_dragged_for_no_paths() {
        assert_eq!(copy_files(&[]), Err(PlatformError::Failed));
        assert_eq!(start_drag(&[]), Err(PlatformError::Failed));
    }

    #[test]
    fn an_unpaired_surrogate_in_a_path_is_kept_in_the_text() {
        use std::os::windows::ffi::OsStringExt;
        let odd: Vec<u16> = vec![u16::from(b'C'), u16::from(b':'), 0xD800, u16::from(b'x')];
        let path = PathBuf::from(std::ffi::OsString::from_wide(&odd));
        let units = paths_text_units(&[path.clone(), PathBuf::from(r"C:\b")]);
        let mut expect = odd;
        expect.extend([13, 10]);
        expect.extend(r"C:\b".encode_utf16());
        expect.push(0);
        assert_eq!(units, expect);
    }
}
