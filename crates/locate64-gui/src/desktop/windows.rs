//! Windows: `ShellExecuteExW` (open), `SHOpenFolderAndSelectItems` (reveal)
//! and the clipboard's `CF_UNICODETEXT` (copy). Theme and locale come from
//! the command line tools, as on the platforms without a native source yet.
//! File-type icons come from the shell's system image lists
//! (`SHGetFileInfoW` + `SHGetImageList`). Those icons are not theme-aware (the
//! shell has one icon per type, whatever the colour scheme), so `icon_for`
//! ignores `dark`.

use super::os_appearance;
use super::{DesktopPlatform, PlatformError};
use crate::icons::{IconImage, IconTarget, TypeKey};
use locate64_core::settings_window::ColorScheme;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_NO_ASSOCIATION, ERROR_PATH_NOT_FOUND,
    GetLastError, GlobalFree, HANDLE,
};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, ReleaseDC,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::{
    ILFindLastID, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHFILEINFOW,
    SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW, SHGetImageList,
    SHOpenFolderAndSelectItems, SHParseDisplayName, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetIconInfo, HICON, ICONINFO, SW_SHOWNORMAL,
};

/// The Windows desktop.
#[derive(Default)]
pub struct WindowsPlatform;

impl DesktopPlatform for WindowsPlatform {
    fn per_file_icon_extensions() -> &'static [&'static str] {
        &["exe", "ico", "lnk"]
    }

    fn icon_for(&self, target: IconTarget<'_>, size: u32, _dark: bool) -> Option<IconImage> {
        let _com = ComScope::enter();
        shell_icon(target, size)
    }

    fn open(&self, paths: &[PathBuf]) -> Result<(), PlatformError> {
        let _com = ComScope::enter();
        first_error(paths.iter().map(|p| shell_open(p)))
    }

    fn reveal(&self, paths: &[PathBuf]) -> Result<(), PlatformError> {
        let _com = ComScope::enter();
        let checks: Vec<_> = paths.iter().map(|p| check_exists(p)).collect();
        let existing: Vec<&Path> = paths
            .iter()
            .zip(&checks)
            .filter(|(_, c)| c.is_ok())
            .map(|(p, _)| p.as_path())
            .collect();
        let shown = group_by_parent(&existing)
            .into_iter()
            .map(|(parent, children)| match parent {
                Some(parent) => select_in_folder(parent, &children),
                // A drive or share root has no folder to show it in.
                None => first_error(children.iter().map(|c| reveal_root(c))),
            });
        first_error(checks.into_iter().chain(shown))
    }

    fn copy_paths(&self, text: &str) -> Result<(), PlatformError> {
        set_clipboard_text(&crlf(text))
    }

    fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        if !is_web_url(url) {
            return Err(PlatformError::Failed);
        }
        let _com = ComScope::enter();
        shell_execute(&url.encode_utf16().chain([0]).collect::<Vec<u16>>())
    }

    fn watch_theme(&self, on_change: Box<dyn Fn(ColorScheme) + Send>) {
        os_appearance::command_line::watch_theme(on_change);
    }

    fn locale(&self) -> Option<String> {
        os_appearance::command_line::locale()
    }
}

/// Keeps COM initialised on this thread for the shell calls that need it.
struct ComScope(bool);

impl ComScope {
    fn enter() -> ComScope {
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

const SHIL_EXTRALARGE: i32 = 2;
const SHIL_JUMBO: i32 = 4;
/// The longest extension looked up (the shell's own limit is far lower).
const MAX_EXTENSION: usize = 200;

/// `SHIL_*` list sizes: small 16, large 32, extra large 48, jumbo 256.
fn image_list_for(size: u32) -> i32 {
    match size {
        0..=16 => 1,
        17..=32 => 0,
        33..=48 => SHIL_EXTRALARGE,
        _ => SHIL_JUMBO,
    }
}

/// Whether every visible pixel of `image` lies within the top-left
/// `limit` x `limit` corner (also true for a blank image).
fn fits_in_origin_box(image: &IconImage, limit: u32) -> bool {
    image
        .rgba
        .chunks(4)
        .enumerate()
        .filter(|(_, p)| p[3] > 0)
        .all(|(i, _)| {
            let (x, y) = (i as u32 % image.width, i as u32 / image.width);
            x < limit && y < limit
        })
}

/// `IID_IImageList`.
const IID_IIMAGELIST: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0x46EB5926,
    data2: 0x582E,
    data3: 0x4017,
    data4: [0x9F, 0xDF, 0xE8, 0x99, 0x8D, 0xAA, 0x09, 0x50],
};

/// The shell sets up its system image lists on the first `SHGetFileInfoW`
/// call, and that call fails when two threads race into it. One type-only
/// call (nothing on disk) settles it before any lookup, so steady-state
/// lookups, a slow real-path one included, never wait for each other.
fn warm_up_shell() {
    static WARM: std::sync::Once = std::sync::Once::new();
    WARM.call_once(|| {
        let name: Vec<u16> = "x.txt".encode_utf16().chain([0]).collect();
        // SAFETY: SHFILEINFOW is plain data.
        let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
        // SAFETY: `name` is NUL-terminated; `info` is a valid out structure of the size passed.
        unsafe {
            SHGetFileInfoW(
                name.as_ptr(),
                FILE_ATTRIBUTE_NORMAL,
                &mut info,
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES,
            )
        };
    });
}

/// The shell icon of a type (no disk access: the name is only a dummy) or of
/// an existing file, from the shell's image list nearest to `size`.
fn shell_icon(target: IconTarget<'_>, size: u32) -> Option<IconImage> {
    let (name, attributes, flags) = match target {
        IconTarget::File(path) => (wide_path(path), 0, SHGFI_SYSICONINDEX),
        IconTarget::Type(key) => {
            let (dummy, attributes) = match key {
                TypeKey::Folder => ("x".to_owned(), FILE_ATTRIBUTE_DIRECTORY),
                TypeKey::Plain => ("x".to_owned(), FILE_ATTRIBUTE_NORMAL),
                TypeKey::Extension(ext) => {
                    if ext.is_empty()
                        || ext.len() > MAX_EXTENSION
                        || ext.contains(['\\', '/', '\0'])
                    {
                        return None;
                    }
                    (format!("x.{ext}"), FILE_ATTRIBUTE_NORMAL)
                }
            };
            let name: Vec<u16> = dummy.encode_utf16().chain([0]).collect();
            (
                name,
                attributes,
                SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES,
            )
        }
    };
    // SAFETY: SHFILEINFOW is plain data.
    let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
    warm_up_shell();
    // SAFETY: `name` is NUL-terminated; `info` is a valid out structure of the size passed.
    let found = unsafe {
        SHGetFileInfoW(
            name.as_ptr(),
            attributes,
            &mut info,
            std::mem::size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    if found == 0 {
        return None;
    }
    let wanted = image_list_for(size);
    let image = list_icon(wanted, info.iIcon)?;
    if wanted == SHIL_JUMBO && fits_in_origin_box(&image, 48) {
        // No 256 px image: the shell drew the small one in the corner.
        return list_icon(SHIL_EXTRALARGE, info.iIcon);
    }
    Some(image)
}

/// Icon `index` of the shell image list `which` (`SHIL_*`).
fn list_icon(which: i32, index: i32) -> Option<IconImage> {
    let mut list: *mut std::ffi::c_void = null_mut();
    // SAFETY: on success `list` receives an owned IImageList reference.
    let hr = unsafe { SHGetImageList(which, &IID_IIMAGELIST, &mut list) };
    if hr < 0 || list.is_null() {
        return None;
    }
    // IImageList vtable: IUnknown (0..=2), then Add .. Remove (3..=9), GetIcon.
    type GetIcon = unsafe extern "system" fn(*mut std::ffi::c_void, i32, u32, *mut HICON) -> i32;
    type Release = unsafe extern "system" fn(*mut std::ffi::c_void) -> u32;
    // SAFETY: `list` is a live COM object whose first field is its vtable.
    let (get_icon, release) = unsafe {
        let vtable = *(list as *const *const usize);
        (
            std::mem::transmute::<usize, GetIcon>(*vtable.add(10)),
            std::mem::transmute::<usize, Release>(*vtable.add(2)),
        )
    };
    let mut icon: HICON = null_mut();
    const ILD_TRANSPARENT: u32 = 1;
    // SAFETY: `list` is live; `icon` receives an icon we destroy below.
    let hr = unsafe { get_icon(list, index, ILD_TRANSPARENT, &mut icon) };
    // SAFETY: balances the reference `SHGetImageList` gave us.
    unsafe { release(list) };
    if hr < 0 || icon.is_null() {
        return None;
    }
    let image = icon_pixels(icon);
    // SAFETY: `icon` is ours (from `GetIcon`) and no longer used.
    unsafe { DestroyIcon(icon) };
    image
}

/// Owns a GDI bitmap handle.
struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle came from `GetIconInfo` and is deleted once.
            unsafe { DeleteObject(self.0) };
        }
    }
}

/// Reads `bitmap` as top-down 32-bit BGRA, `width` x `height` pixels.
fn bitmap_bgra(bitmap: HBITMAP, width: i32, height: i32) -> Option<Vec<u8>> {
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

/// An icon as straight RGBA. Icons with a real alpha channel use it; older
/// ones (no alpha anywhere) are opaque where their AND mask is black.
fn icon_pixels(icon: HICON) -> Option<IconImage> {
    // SAFETY: plain data.
    let mut info: ICONINFO = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a valid out structure.
    if unsafe { GetIconInfo(icon, &mut info) } == 0 {
        return None;
    }
    // Both bitmaps are ours to delete, on every path.
    let color = Bitmap(info.hbmColor);
    let mask = Bitmap(info.hbmMask);
    if color.0.is_null() {
        return None; // a monochrome cursor-style icon
    }
    // SAFETY: plain data.
    let mut bm: BITMAP = unsafe { std::mem::zeroed() };
    // SAFETY: `bm` is the BITMAP the call fills.
    let got = unsafe {
        GetObjectW(
            color.0,
            std::mem::size_of::<BITMAP>() as i32,
            (&mut bm as *mut BITMAP).cast(),
        )
    };
    let (width, height) = (bm.bmWidth, bm.bmHeight);
    if got == 0 || width <= 0 || height <= 0 || width > 1024 || height > 1024 {
        return None;
    }
    let mut bgra = bitmap_bgra(color.0, width, height)?;
    if bgra.chunks(4).all(|p| p[3] == 0) {
        let mask_bgra = (!mask.0.is_null())
            .then(|| bitmap_bgra(mask.0, width, height))
            .flatten();
        for (i, p) in bgra.chunks_mut(4).enumerate() {
            let opaque = mask_bgra.as_ref().is_none_or(|m| m[i * 4] == 0);
            p[3] = if opaque { 255 } else { 0 };
        }
    }
    for p in bgra.chunks_mut(4) {
        p.swap(0, 2);
    }
    Some(IconImage {
        width: width as u32,
        height: height as u32,
        rgba: bgra,
    })
}

fn first_error(
    results: impl IntoIterator<Item = Result<(), PlatformError>>,
) -> Result<(), PlatformError> {
    // Collecting first is load-bearing: every path must be tried, not only up to the first error.
    let all: Vec<_> = results.into_iter().collect();
    all.into_iter().find(|r| r.is_err()).unwrap_or(Ok(()))
}

fn check_exists(path: &Path) -> Result<(), PlatformError> {
    std::fs::symlink_metadata(path)
        .map(|_| ())
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => PlatformError::NotFound,
            std::io::ErrorKind::PermissionDenied => PlatformError::PermissionDenied,
            _ => PlatformError::Failed,
        })
}

/// The path as the shell wants it, UTF-16 without a terminator: backslash
/// separators (it does not always accept `/`), and no `\\?\` prefix
/// (`\\?\UNC\server` becomes `\\server`).
fn shell_text(path: &Path) -> Vec<u16> {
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
fn wide_path(path: &Path) -> Vec<u16> {
    let mut wide = shell_text(path);
    wide.push(0);
    wide
}

fn win_error(code: u32) -> PlatformError {
    match code {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => PlatformError::NotFound,
        ERROR_ACCESS_DENIED => PlatformError::PermissionDenied,
        ERROR_NO_ASSOCIATION => PlatformError::NoHandler,
        _ => PlatformError::Failed,
    }
}

/// The default verb on `path`: the default application, or Explorer for a folder.
fn shell_open(path: &Path) -> Result<(), PlatformError> {
    check_exists(path)?;
    shell_execute(&wide_path(path))
}

/// Whether `url` is one `open_url` hands to the shell: `http://` or `https://`.
fn is_web_url(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// `ShellExecuteExW` with the default verb on a NUL-terminated `file`.
fn shell_execute(file: &[u16]) -> Result<(), PlatformError> {
    shell_execute_verb(file, null())
}

/// Opens the folder `path` with the explicit `open` verb. A path that is not
/// a folder is refused, so that no file's own verb can run from here.
fn open_folder(path: &Path) -> Result<(), PlatformError> {
    check_exists(path)?;
    if !std::fs::metadata(path).is_ok_and(|m| m.is_dir()) {
        return Err(PlatformError::Failed);
    }
    let verb: Vec<u16> = "open".encode_utf16().chain([0]).collect();
    shell_execute_verb(&wide_path(path), verb.as_ptr())
}

/// `ShellExecuteExW` on a NUL-terminated `file` with a NUL-terminated `verb`
/// (null: the default verb).
fn shell_execute_verb(file: &[u16], verb: *const u16) -> Result<(), PlatformError> {
    // SAFETY: an all-zero SHELLEXECUTEINFOW is valid (null pointers, no flags);
    // `file` and `verb` outlive the call.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
        info.lpVerb = verb;
        info.lpFile = file.as_ptr();
        info.nShow = SW_SHOWNORMAL;
        if ShellExecuteExW(&mut info) != 0 {
            Ok(())
        } else {
            Err(win_error(GetLastError()))
        }
    }
}

/// The paths grouped by parent folder (compared case-insensitively, as the
/// file system does), in order of first appearance; a path without a parent
/// (a drive or share root) is in the group of `None`.
fn group_by_parent<'a>(paths: &[&'a Path]) -> Vec<(Option<&'a Path>, Vec<&'a Path>)> {
    let key = |p: &Path| String::from_utf16_lossy(&shell_text(p)).to_lowercase();
    // Each group keeps its parent's key, computed once.
    let mut groups: Vec<(Option<String>, Option<&Path>, Vec<&Path>)> = Vec::new();
    for &path in paths {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
        let parent_key = parent.map(key);
        match groups.iter_mut().find(|(k, _, _)| *k == parent_key) {
            Some((_, _, children)) => children.push(path),
            None => groups.push((parent_key, parent, vec![path])),
        }
    }
    groups.into_iter().map(|(_, p, c)| (p, c)).collect()
}

/// An item ID list the shell allocated, freed on drop.
struct Pidl(*mut ITEMIDLIST);

impl Pidl {
    fn parse(path: &Path) -> Result<Pidl, PlatformError> {
        let wide = wide_path(path);
        let mut pidl = null_mut();
        // SAFETY: `wide` is NUL-terminated; `pidl` receives a shell allocation.
        let hr = unsafe { SHParseDisplayName(wide.as_ptr(), null_mut(), &mut pidl, 0, null_mut()) };
        if hr >= 0 && !pidl.is_null() {
            Ok(Pidl(pidl))
        } else {
            Err(PlatformError::Failed)
        }
    }
}

impl Drop for Pidl {
    fn drop(&mut self) {
        // SAFETY: allocated by the shell for this value, freed once.
        unsafe { CoTaskMemFree(self.0 as *const _) };
    }
}

/// Shows the root of a drive or share in its parent (This PC, the network
/// folder), selected. Never the default verb: a drive's AutoRun or a shell
/// extension could take that over.
fn reveal_root(root: &Path) -> Result<(), PlatformError> {
    let pidl = Pidl::parse(root)?;
    // SAFETY: `pidl` is valid for the call; no children means "select the folder itself".
    let hr = unsafe { SHOpenFolderAndSelectItems(pidl.0, 0, null(), 0) };
    if hr >= 0 {
        Ok(())
    } else {
        Err(PlatformError::Failed)
    }
}

/// One Explorer window on `parent` with `children` selected. Where the shell
/// cannot do that, `parent` is opened as a folder instead.
fn select_in_folder(parent: &Path, children: &[&Path]) -> Result<(), PlatformError> {
    match select_items(parent, children) {
        Ok(children_result) => children_result,
        Err(_) => open_folder(parent),
    }
}

/// Selects `children` in `parent`. The outer error: nothing could be shown;
/// the inner result: the first child that could not be selected, the others
/// having been.
fn select_items(
    parent: &Path,
    children: &[&Path],
) -> Result<Result<(), PlatformError>, PlatformError> {
    let folder = Pidl::parse(parent)?;
    // A child the shell cannot parse is skipped, the first such error kept,
    // and the others are still selected.
    let mut first_failure = None;
    let mut items: Vec<Pidl> = Vec::new();
    for child in children {
        match Pidl::parse(child) {
            Ok(pidl) => items.push(pidl),
            Err(e) => {
                first_failure.get_or_insert(e);
            }
        }
    }
    if items.is_empty() {
        return Err(first_failure.unwrap_or(PlatformError::Failed));
    }
    // The last ID of each absolute list names the item inside its folder.
    // SAFETY: the pointers stay valid while `items` is alive.
    let relative: Vec<*const ITEMIDLIST> = items
        .iter()
        .map(|i| unsafe { ILFindLastID(i.0) as *const ITEMIDLIST })
        .collect();
    // SAFETY: `folder` and `relative` are valid for the call.
    let hr = unsafe {
        SHOpenFolderAndSelectItems(folder.0, relative.len() as u32, relative.as_ptr(), 0)
    };
    if hr < 0 {
        return Err(PlatformError::Failed);
    }
    Ok(first_failure.map_or(Ok(()), Err))
}

/// `text` with every line break as CR LF, the clipboard's convention.
fn crlf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

/// Replaces the clipboard's content with `text` as `CF_UNICODETEXT`.
fn set_clipboard_text(text: &str) -> Result<(), PlatformError> {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let bytes = wide.len() * 2;
    // SAFETY: the memory block is written while locked and then owned by the
    // clipboard on success, or freed here when it was not taken.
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
        if !opened {
            return Err(PlatformError::Failed);
        }
        let result = (|| {
            if EmptyClipboard() == 0 {
                return Err(PlatformError::Failed);
            }
            let block: HANDLE = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if block.is_null() {
                return Err(PlatformError::Failed);
            }
            let dest = GlobalLock(block) as *mut u16;
            if dest.is_null() {
                GlobalFree(block);
                return Err(PlatformError::Failed);
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dest, wide.len());
            GlobalUnlock(block);
            if SetClipboardData(CF_UNICODETEXT as u32, block).is_null() {
                GlobalFree(block);
                return Err(PlatformError::Failed);
            }
            Ok(())
        })();
        CloseClipboard();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_grouped_per_parent_folder_in_first_seen_order() {
        let a1 = Path::new("C:\\a\\1.txt");
        let b1 = Path::new("C:\\b\\1.txt");
        let a2 = Path::new("C:\\a\\2.txt");
        let root = Path::new("C:\\");
        let groups = group_by_parent(&[a1, b1, a2, root]);
        assert_eq!(
            groups,
            vec![
                (Some(Path::new("C:\\a")), vec![a1, a2]),
                (Some(Path::new("C:\\b")), vec![b1]),
                (None, vec![root]),
            ]
        );
    }

    #[test]
    fn parents_that_differ_only_in_case_or_prefix_are_one_folder() {
        let a = Path::new("C:\\Data\\1.txt");
        let b = Path::new("c:/data/2.txt");
        let c = Path::new("\\\\?\\C:\\DATA\\3.txt");
        let groups = group_by_parent(&[a, b, c]);
        assert_eq!(groups.len(), 1, "{groups:?}");
        assert_eq!(groups[0].1, vec![a, b, c]);
    }

    #[test]
    fn the_extended_length_prefix_is_stripped_for_the_shell() {
        let text = |p: &str| String::from_utf16_lossy(&shell_text(Path::new(p)));
        assert_eq!(text("\\\\?\\C:\\a\\b.txt"), "C:\\a\\b.txt");
        assert_eq!(
            text("\\\\?\\UNC\\srv\\share\\b.txt"),
            "\\\\srv\\share\\b.txt"
        );
        assert_eq!(text("C:/a/b.txt"), "C:\\a\\b.txt");
        // Other device paths are left alone.
        assert_eq!(
            text("\\\\?\\Volume{1234}\\a.txt"),
            "\\\\?\\Volume{1234}\\a.txt"
        );
        assert_eq!(text("\\\\.\\C:\\a.txt"), "\\\\.\\C:\\a.txt");
    }

    #[test]
    fn only_http_and_https_urls_are_opened() {
        assert!(is_web_url("https://example.com/a"));
        assert!(is_web_url("HTTP://example.com"));
        assert!(!is_web_url("file:///C:/Windows/notepad.exe"));
        assert!(!is_web_url("C:\\Windows\\notepad.exe"));
        assert!(!is_web_url("javascript:alert(1)"));
        assert!(!is_web_url(""));
        assert_eq!(
            WindowsPlatform.open_url("file:///C:/Windows/notepad.exe"),
            Err(PlatformError::Failed)
        );
    }

    fn synthetic(side: u32, visible: &[(u32, u32)]) -> IconImage {
        let mut rgba = vec![0; (side * side * 4) as usize];
        for (x, y) in visible {
            rgba[((y * side + x) * 4 + 3) as usize] = 255;
        }
        IconImage {
            width: side,
            height: side,
            rgba,
        }
    }

    #[test]
    fn a_small_icon_in_the_corner_of_a_jumbo_canvas_is_detected() {
        assert!(fits_in_origin_box(&synthetic(256, &[(0, 0), (47, 47)]), 48));
        assert!(fits_in_origin_box(&synthetic(256, &[]), 48));
        assert!(!fits_in_origin_box(&synthetic(256, &[(0, 0), (48, 3)]), 48));
        assert!(!fits_in_origin_box(&synthetic(256, &[(3, 200)]), 48));
        // Centred, not in the corner: a real jumbo icon.
        assert!(!fits_in_origin_box(&synthetic(256, &[(100, 100)]), 48));
    }

    #[test]
    fn line_breaks_become_crlf_without_doubling() {
        assert_eq!(crlf("a\nb\r\nc"), "a\r\nb\r\nc");
    }
}
