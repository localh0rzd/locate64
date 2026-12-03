//! Open with on Windows: the shell's registered handlers for a file type
//! (`SHAssocEnumHandlers`), launching one with files (`IAssocHandler::Invoke`
//! on a shell data object) and the system "Open with" dialog
//! (`SHOpenWithDialog`).

use super::windows::{Pidl, check_exists, first_error, win_error};
use super::{Handler, PlatformError};
use crate::win32::{ComPtr, ComScope, wide_path};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::ERROR_CANCELLED;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{
    ASSOC_FILTER_RECOMMENDED, ASSOCF_NOTRUNCATE, ASSOCSTR_EXECUTABLE, AssocQueryStringW, OAIF_EXEC,
    OPENASINFO, SHAssocEnumHandlers, SHCreateDataObject, SHLoadIndirectString, SHOpenWithDialog,
};
use windows_sys::core::GUID;

/// The longest extension looked up (the shell's own limit is far lower).
const MAX_EXTENSION: usize = 200;

/// `IID_IDataObject`.
const IID_IDATAOBJECT: GUID = GUID {
    data1: 0x0000010e,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};

/// The empty item ID list (a lone terminator): the desktop folder, relative to
/// which an absolute list names an item.
static DESKTOP_FOLDER: [u16; 1] = [0];

/// A method that hands back one shell-allocated string.
type StringOut = unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32;
type GetIconLocation = unsafe extern "system" fn(*mut c_void, *mut *mut u16, *mut i32) -> i32;
type Invoke = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type Next = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> i32;

// IAssocHandler vtable: IUnknown (0..=2), GetName, GetUIName, GetIconLocation,
// IsRecommended, MakeDefault, Invoke, CreateInvoker.
const GET_NAME: usize = 3;
const GET_UI_NAME: usize = 4;
const GET_ICON_LOCATION: usize = 5;
const INVOKE: usize = 8;
// IEnumAssocHandlers vtable: IUnknown (0..=2), Next.
const ENUM_NEXT: usize = 3;

/// `.ext` for the shell, or `None` for a path whose type cannot be looked up.
fn extension_key(path: &Path) -> Option<Vec<u16>> {
    let ext = path.extension()?.to_str()?;
    if ext.is_empty() || ext.len() > MAX_EXTENSION || ext.contains(['\0', '\\', '/']) {
        return None;
    }
    Some(format!(".{ext}").encode_utf16().chain([0]).collect())
}

/// Takes a shell-allocated NUL-terminated string.
fn take_string(raw: *mut u16) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    // SAFETY: the shell returned a NUL-terminated string that we free once.
    let text = unsafe {
        let mut len = 0;
        while *raw.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(raw, len))
    };
    // SAFETY: CoTaskMem allocation owned by us.
    unsafe { CoTaskMemFree(raw as *const _) };
    Some(text)
}

/// The executable the shell opens `ext` (with its dot, NUL-terminated) with.
fn default_executable(ext: &[u16]) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `ext` is NUL-terminated; `buf` holds `len` units.
    let hr = unsafe {
        AssocQueryStringW(
            ASSOCF_NOTRUNCATE,
            ASSOCSTR_EXECUTABLE,
            ext.as_ptr(),
            null(),
            buf.as_mut_ptr(),
            &mut len,
        )
    };
    if hr < 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

/// The file name part, lower case, of an executable path or name.
fn file_name_key(text: &str) -> String {
    text.rsplit(['\\', '/'])
        .next()
        .unwrap_or(text)
        .to_lowercase()
}

/// The ids of `ids` that are the default executable: those equal to it as a
/// path (case-insensitively), else, only if there are none, those with its
/// file name.
fn default_flags(ids: &[&str], executable: Option<&str>) -> Vec<bool> {
    let Some(exe) = executable else {
        return vec![false; ids.len()];
    };
    let full: Vec<bool> = ids.iter().map(|i| i.eq_ignore_ascii_case(exe)).collect();
    if full.contains(&true) {
        return full;
    }
    let name = file_name_key(exe);
    ids.iter().map(|i| file_name_key(i) == name).collect()
}

/// The registered handlers for `ext` with their ids (`GetName`), without
/// those that have no id and without repeats.
fn raw_handlers(ext: &[u16]) -> Vec<(ComPtr, String)> {
    let mut list: *mut c_void = null_mut();
    // SAFETY: `ext` is NUL-terminated; on success `list` is an owned enumerator.
    let hr = unsafe { SHAssocEnumHandlers(ext.as_ptr(), ASSOC_FILTER_RECOMMENDED, &mut list) };
    if hr < 0 || list.is_null() {
        return Vec::new();
    }
    let list = ComPtr::new(list);
    // SAFETY: slot 3 of IEnumAssocHandlers is Next.
    let next = unsafe { list.slot::<Next>(ENUM_NEXT) };
    let mut found: Vec<(ComPtr, String)> = Vec::new();
    loop {
        let mut raw: *mut c_void = null_mut();
        let mut fetched = 0u32;
        // SAFETY: `list` is live; one element is requested into `raw`.
        let hr = unsafe { next(list.as_ptr(), 1, &mut raw, &mut fetched) };
        if hr < 0 || fetched == 0 || raw.is_null() {
            break;
        }
        let object = ComPtr::new(raw);
        match call_string(&object, GET_NAME) {
            Some(id) if !id.is_empty() && !found.iter().any(|(_, i)| *i == id) => {
                found.push((object, id));
            }
            _ => {}
        }
    }
    found
}

/// The recommended handlers for `ext`, the default first.
fn enumerate(ext: &[u16]) -> Vec<Handler> {
    let raw = raw_handlers(ext);
    let executable = default_executable(ext);
    let ids: Vec<&str> = raw.iter().map(|(_, id)| id.as_str()).collect();
    let defaults = default_flags(&ids, executable.as_deref());
    let mut found: Vec<Handler> = raw
        .into_iter()
        .zip(defaults)
        .map(|((object, id), is_default)| {
            let name = call_string(&object, GET_UI_NAME)
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| file_name_key(&id));
            let icon = icon_location(&object);
            Handler {
                id,
                name,
                icon,
                is_default,
            }
        })
        .collect();
    // Stable: the shell's order is kept among the rest.
    found.sort_by_key(|h| !h.is_default);
    found
}

/// The handler `id` registered for `ext`.
fn find_handler(ext: &[u16], id: &str) -> Option<ComPtr> {
    raw_handlers(ext)
        .into_iter()
        .find(|(_, i)| i == id)
        .map(|(object, _)| object)
}

/// `GetName` (slot 3) or `GetUIName` (slot 4).
fn call_string(object: &ComPtr, slot: usize) -> Option<String> {
    debug_assert!(slot == GET_NAME || slot == GET_UI_NAME);
    let mut out: *mut u16 = null_mut();
    // SAFETY: both slots have the shape `HRESULT (PWSTR *)`.
    let hr = unsafe { object.slot::<StringOut>(slot)(object.as_ptr(), &mut out) };
    if hr < 0 {
        return None;
    }
    take_string(out)
}

/// An icon path that may be an indirect string (`@{package?ms-resource://..}`
/// of a packaged app), as a path to an existing file; `None` where it does
/// not resolve to one.
fn resolve_icon_path(path: &str) -> Option<String> {
    if !path.starts_with('@') {
        return Some(path.to_owned());
    }
    let source: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let mut out = vec![0u16; 1024];
    // SAFETY: `source` is NUL-terminated; `out` holds the units passed.
    let hr = unsafe {
        SHLoadIndirectString(source.as_ptr(), out.as_mut_ptr(), out.len() as u32, null())
    };
    if hr < 0 {
        return None;
    }
    let end = out.iter().position(|&c| c == 0).unwrap_or(out.len());
    let resolved = String::from_utf16_lossy(&out[..end]);
    (!resolved.starts_with('@') && Path::new(&resolved).is_file()).then_some(resolved)
}

/// The handler's icon as `path,index` (an `.exe`, `.dll` or `.ico` file).
fn icon_location(object: &ComPtr) -> Option<String> {
    let mut path: *mut u16 = null_mut();
    let mut index = 0i32;
    // SAFETY: slot 5 is GetIconLocation(PWSTR *, int *).
    let hr = unsafe {
        object.slot::<GetIconLocation>(GET_ICON_LOCATION)(object.as_ptr(), &mut path, &mut index)
    };
    if hr < 0 {
        return None;
    }
    let path = take_string(path).filter(|p| !p.is_empty())?;
    resolve_icon_path(&path).map(|p| format!("{p},{index}"))
}

/// The applications registered for the type of `path` (none for a folder or
/// a path without an extension); a missing file is an error.
pub(super) fn handlers_of(path: &Path) -> Result<Vec<Handler>, PlatformError> {
    check_exists(path)?;
    if std::fs::metadata(path).is_ok_and(|m| m.is_dir()) {
        return Ok(Vec::new());
    }
    let Some(ext) = extension_key(path) else {
        return Ok(Vec::new());
    };
    Ok(enumerate(&ext))
}

/// An `HRESULT` from `Invoke` as a platform error; a dismissed handler
/// (`ERROR_CANCELLED`) is not one.
fn invoke_result(hr: i32) -> Result<(), PlatformError> {
    if hr >= 0 {
        return Ok(());
    }
    // HRESULT_FROM_WIN32 codes carry the Win32 error in the low word.
    if (hr as u32) >> 16 == 0x8007 {
        let code = (hr as u32) & 0xFFFF;
        return if code == ERROR_CANCELLED {
            Ok(())
        } else {
            Err(win_error(code))
        };
    }
    Err(PlatformError::Failed)
}

/// Opens every path with `handler`, one of [`handlers_of`] for them. The
/// paths are grouped by extension and the handler of that id is invoked for
/// each group.
pub(super) fn open_with(handler: &Handler, paths: &[PathBuf]) -> Result<(), PlatformError> {
    first_error(paths.iter().map(|p| check_exists(p)))?;
    let mut groups: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for path in paths {
        if std::fs::metadata(path).is_ok_and(|m| m.is_dir()) || extension_key(path).is_none() {
            return Err(PlatformError::NoHandler);
        }
        let key = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        groups.entry(key).or_default().push(path.clone());
    }
    first_error(groups.values().map(|group| {
        let ext = extension_key(&group[0]).ok_or(PlatformError::NoHandler)?;
        let object = find_handler(&ext, &handler.id).ok_or(PlatformError::NoHandler)?;
        let data = data_object_for(group)?;
        // SAFETY: slot 8 of IAssocHandler is Invoke(IDataObject *).
        let hr = unsafe { object.slot::<Invoke>(INVOKE)(object.as_ptr(), data.as_ptr()) };
        invoke_result(hr)
    }))
}

/// A shell data object carrying `paths` as files.
fn data_object_for(paths: &[PathBuf]) -> Result<ComPtr, PlatformError> {
    let pidls: Vec<Pidl> = paths
        .iter()
        .map(|p| Pidl::parse(p))
        .collect::<Result<_, _>>()?;
    let raw: Vec<*const _> = pidls.iter().map(|p| p.as_ptr() as *const _).collect();
    let mut out: *mut c_void = null_mut();
    // SAFETY: the empty list is the desktop, so the absolute lists are relative to it; valid while `pidls` lives.
    let hr = unsafe {
        SHCreateDataObject(
            &DESKTOP_FOLDER as *const _ as *const _,
            raw.len() as u32,
            raw.as_ptr(),
            null_mut(),
            &IID_IDATAOBJECT,
            &mut out,
        )
    };
    let data = ComPtr::new(out);
    if hr >= 0 && !data.is_null() {
        Ok(data)
    } else {
        Err(PlatformError::Failed)
    }
}

/// The system "Open with" dialog for `path`; the shell opens the file with
/// the choice. The dialog is modal, so it runs on its own thread and this
/// returns once the file is known to exist. It offers no association
/// changes (`OAIF_ALLOW_REGISTRATION` is left out on purpose).
pub(super) fn system_open_with_dialog(path: &Path) -> Result<(), PlatformError> {
    check_exists(path)?;
    let file = wide_path(path);
    std::thread::Builder::new()
        .name("open-with-dialog".into())
        .spawn(move || {
            let _com = ComScope::enter();
            let info = OPENASINFO {
                pcszFile: file.as_ptr(),
                pcszClass: null(),
                oaifInFlags: OAIF_EXEC,
            };
            // SAFETY: `info` and `file` outlive the call. Failure and a
            // dismissed dialog alike have nobody left to tell.
            unsafe { SHOpenWithDialog(null_mut(), &info) };
        })
        .map(|_| ())
        .map_err(|_| PlatformError::Failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED_HGLOBAL};
    use windows_sys::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
    use windows_sys::Win32::UI::Shell::{DragQueryFileW, HDROP};

    #[test]
    fn extension_keys_are_dotted_and_bounded() {
        let key = |p: &str| {
            extension_key(Path::new(p)).map(|k| String::from_utf16_lossy(&k[..k.len() - 1]))
        };
        assert_eq!(key("C:\\a\\b.TXT").as_deref(), Some(".TXT"));
        assert_eq!(key("C:\\a\\README"), None);
        assert_eq!(key("C:\\a\\x."), None);
        assert_eq!(key(&format!("a.{}", "e".repeat(300))), None);
    }

    #[test]
    fn executables_compare_by_lower_case_file_name() {
        assert_eq!(file_name_key("C:\\Windows\\NOTEPAD.EXE"), "notepad.exe");
        assert_eq!(file_name_key("notepad.exe"), "notepad.exe");
    }

    #[test]
    fn the_default_is_found_by_full_path_before_file_name() {
        let ids = ["C:\\a\\app.exe", "C:\\b\\app.exe"];
        assert_eq!(
            default_flags(&ids, Some("c:\\B\\APP.exe")),
            vec![false, true]
        );
        // No full-path match: every handler with that file name.
        assert_eq!(default_flags(&ids, Some("app.exe")), vec![true, true]);
        assert_eq!(default_flags(&ids, Some("other.exe")), vec![false, false]);
        assert_eq!(default_flags(&ids, None), vec![false, false]);
    }

    #[test]
    fn handlers_ids_names_and_icons_are_usable_for_common_types() {
        let _com = ComScope::enter();
        let dir = tempfile::tempdir().unwrap();
        for ext in ["txt", "html", "png", "pdf"] {
            let file = dir.path().join(format!("f.{ext}"));
            std::fs::write(&file, "x").unwrap();
            for h in handlers_of(&file).unwrap() {
                assert!(!h.id.is_empty() && !h.name.is_empty(), "{ext}: {h:?}");
                if let Some(icon) = &h.icon {
                    assert!(!icon.starts_with('@'), "{ext}: {h:?}");
                }
            }
        }
    }

    #[test]
    fn a_folder_has_no_handlers_even_when_named_like_a_file() {
        let _com = ComScope::enter();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("photos.jpg");
        std::fs::create_dir(&folder).unwrap();
        assert_eq!(handlers_of(&folder), Ok(Vec::new()));
        let handler = Handler {
            id: "x".into(),
            name: "x".into(),
            icon: None,
            is_default: false,
        };
        assert_eq!(
            open_with(&handler, &[folder]),
            Err(PlatformError::NoHandler)
        );
    }

    #[test]
    fn invoke_results_map_to_platform_errors() {
        assert_eq!(invoke_result(0), Ok(()));
        assert_eq!(invoke_result(0x800704C7u32 as i32), Ok(())); // cancelled
        assert_eq!(
            invoke_result(0x80070002u32 as i32),
            Err(PlatformError::NotFound)
        );
        assert_eq!(
            invoke_result(0x80070005u32 as i32),
            Err(PlatformError::PermissionDenied)
        );
        assert_eq!(
            invoke_result(0x80004005u32 as i32),
            Err(PlatformError::Failed)
        );
    }

    #[test]
    fn the_data_object_for_files_in_two_folders_carries_both_paths() {
        let _com = ComScope::enter();
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let a = dir.path().join("a.txt");
        let b = sub.join("b.txt");
        std::fs::write(&a, "x").unwrap();
        std::fs::write(&b, "x").unwrap();
        let data = data_object_for(&[a.clone(), b.clone()]).unwrap();
        type GetData =
            unsafe extern "system" fn(*mut c_void, *const FORMATETC, *mut STGMEDIUM) -> i32;
        let format = FORMATETC {
            cfFormat: CF_HDROP,
            ptd: null_mut(),
            dwAspect: DVASPECT_CONTENT,
            lindex: -1,
            tymed: TYMED_HGLOBAL as u32,
        };
        // SAFETY: plain data.
        let mut medium: STGMEDIUM = unsafe { std::mem::zeroed() };
        // SAFETY: slot 3 of IDataObject is GetData.
        let hr = unsafe { data.slot::<GetData>(3)(data.as_ptr(), &format, &mut medium) };
        assert_eq!(hr, 0);
        // SAFETY: an HGLOBAL medium whose handle is the HDROP, released below.
        let drop_handle = unsafe { medium.u.hGlobal } as HDROP;
        let mut got = Vec::new();
        // SAFETY: `drop_handle` is a live HDROP; buffers are sized from the query.
        unsafe {
            let count = DragQueryFileW(drop_handle, u32::MAX, null_mut(), 0);
            for i in 0..count {
                let len = DragQueryFileW(drop_handle, i, null_mut(), 0) as usize;
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(drop_handle, i, buf.as_mut_ptr(), buf.len() as u32);
                got.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
            }
            ReleaseStgMedium(&mut medium);
        }
        let canon = |p: &Path| p.canonicalize().unwrap();
        let mut want = vec![canon(&a), canon(&b)];
        let mut got: Vec<_> = got.iter().map(|p| canon(p)).collect();
        want.sort();
        got.sort();
        assert_eq!(got, want);
    }

    #[test]
    fn a_path_the_shell_cannot_parse_gives_no_data_object() {
        let _com = ComScope::enter();
        let gone = PathBuf::from("Z:\\locate64-none\\gone.txt");
        assert_eq!(data_object_for(&[gone]).err(), Some(PlatformError::Failed));
    }
}
