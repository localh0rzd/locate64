//! The Explorer context menu (`IContextMenu` from `SHCreateDefaultContextMenu`)
//! shown from the GUI.
//!
//! Slint's winit event loop knows nothing of the shell's owner-drawn menu
//! items, so the menu does not run on Slint's window: a hidden helper window,
//! owned by the main window, is the owner of `TrackPopupMenuEx`. The menu's
//! modal loop sends `WM_INITMENUPOPUP`, `WM_MEASUREITEM`, `WM_DRAWITEM` and
//! `WM_MENUCHAR` to that owner, and its window procedure hands them to the
//! shell's `IContextMenu2` / `IContextMenu3` (`HandleMenuMsg(2)`), which
//! fills the submenus ("Send to", "Open with") and draws the icons that
//! shell extensions (7-Zip, Git, antivirus) put in the menu.

use super::windows::{Pidl, check_exists, group_by_parent, win_error};
use super::{PlatformError, ShellMenuRequest};
use crate::win32::ComPtr;
use std::ffi::c_void;
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::{
    CMF_EXTENDEDVERBS, CMF_NORMAL, CMIC_MASK_CONTROL_DOWN, CMIC_MASK_PTINVOKE,
    CMIC_MASK_SHIFT_DOWN, CMINVOKECOMMANDINFOEX, DEFCONTEXTMENU, ILFindLastID, SEE_MASK_UNICODE,
    SHBindToParent, SHCreateDefaultContextMenu,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, GWLP_USERDATA,
    GetWindowLongPtrW, RegisterClassExW, SW_SHOWNORMAL, SetWindowLongPtrW, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenuEx, WM_DRAWITEM, WM_INITMENUPOPUP, WM_MEASUREITEM, WM_MENUCHAR,
    WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};

const ID_FIRST: u32 = 1;
const ID_LAST: u32 = 0x7FFF;

/// `IID_IContextMenu`, `IID_IContextMenu2`, `IID_IContextMenu3`, `IID_IShellFolder`.
const IID_ICONTEXTMENU: windows_sys::core::GUID = guid(0x000214e4);
const IID_ICONTEXTMENU2: windows_sys::core::GUID = guid(0x000214f4);
const IID_ICONTEXTMENU3: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0xbcfce0a0,
    data2: 0xec17,
    data3: 0x11d0,
    data4: [0x8d, 0x10, 0x00, 0xa0, 0xc9, 0x0f, 0x27, 0x19],
};
const IID_ISHELLFOLDER: windows_sys::core::GUID = guid(0x000214e6);

/// A shell interface id of the `{xxxxxxxx-0000-0000-C000-000000000046}` family.
const fn guid(data1: u32) -> windows_sys::core::GUID {
    windows_sys::core::GUID {
        data1,
        data2: 0,
        data3: 0,
        data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
    }
}

/// The `QueryContextMenu` flags: the normal Explorer menu; Shift adds the
/// extended verbs (as Explorer's Shift+right-click does). Rename is left out:
/// the menu has no way to edit a name in place.
fn query_flags(extended: bool) -> u32 {
    CMF_NORMAL | if extended { CMF_EXTENDEDVERBS } else { 0 }
}

/// Whether the menu owner passes `message` on to the shell's menu handler.
fn belongs_to_the_shell(message: u32) -> bool {
    matches!(
        message,
        WM_INITMENUPOPUP | WM_MEASUREITEM | WM_DRAWITEM | WM_MENUCHAR
    )
}

/// The shell's menu handler for the open menu: `IContextMenu3` when the
/// object has it, else `IContextMenu2`.
struct MenuHandlers {
    cm3: Option<ComPtr>,
    cm2: Option<ComPtr>,
}

impl MenuHandlers {
    fn of(menu: &ComPtr) -> MenuHandlers {
        MenuHandlers {
            cm3: query_interface(menu, &IID_ICONTEXTMENU3),
            cm2: query_interface(menu, &IID_ICONTEXTMENU2),
        }
    }

    /// Hands `message` to the shell; its result for the window procedure.
    fn handle(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if let Some(cm3) = &self.cm3 {
            type HandleMenuMsg2 =
                unsafe extern "system" fn(*mut c_void, u32, WPARAM, LPARAM, *mut LRESULT) -> i32;
            // SAFETY: slot 7 of IContextMenu3 is HandleMenuMsg2.
            let handle = unsafe { cm3.slot::<HandleMenuMsg2>(7) };
            let mut result: LRESULT = 0;
            // SAFETY: `cm3` is live; `result` is a valid out value.
            let hr = unsafe { handle(cm3.as_ptr(), message, wparam, lparam, &mut result) };
            return (hr >= 0).then_some(result);
        }
        // `IContextMenu2` has no answer to WM_MENUCHAR (only `IContextMenu3` does).
        if message == WM_MENUCHAR {
            return None;
        }
        let cm2 = self.cm2.as_ref()?;
        type HandleMenuMsg = unsafe extern "system" fn(*mut c_void, u32, WPARAM, LPARAM) -> i32;
        // SAFETY: slot 6 of IContextMenu2 is HandleMenuMsg.
        let handle = unsafe { cm2.slot::<HandleMenuMsg>(6) };
        // SAFETY: `cm2` is live.
        let hr = unsafe { handle(cm2.as_ptr(), message, wparam, lparam) };
        // WM_DRAWITEM and WM_MEASUREITEM are answered TRUE, WM_INITMENUPOPUP 0.
        (hr >= 0).then_some(if message == WM_INITMENUPOPUP { 0 } else { 1 })
    }
}

fn query_interface(object: &ComPtr, iid: &windows_sys::core::GUID) -> Option<ComPtr> {
    type QueryInterface = unsafe extern "system" fn(
        *mut c_void,
        *const windows_sys::core::GUID,
        *mut *mut c_void,
    ) -> i32;
    // SAFETY: slot 0 of IUnknown is QueryInterface.
    let query = unsafe { object.slot::<QueryInterface>(0) };
    let mut found: *mut c_void = null_mut();
    // SAFETY: `object` is live; `found` receives an owned reference on success.
    let hr = unsafe { query(object.as_ptr(), iid, &mut found) };
    (hr >= 0 && !found.is_null()).then(|| ComPtr::new(found))
}

/// The window procedure of the hidden menu owner.
unsafe extern "system" fn owner_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if belongs_to_the_shell(message) {
        // SAFETY: the user data is the `MenuHandlers` of the `MenuOwner` that
        // owns this window, which outlives it (see `MenuOwner::drop`), or 0.
        let handlers =
            unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const MenuHandlers).as_ref() };
        if let Some(result) = handlers.and_then(|h| h.handle(message, wparam, lparam)) {
            return result;
        }
    }
    // SAFETY: the arguments are those this procedure was called with.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// The hidden window that owns the menu while it runs, with the handlers its
/// procedure forwards to.
struct MenuOwner {
    hwnd: HWND,
    _handlers: Box<MenuHandlers>,
}

impl MenuOwner {
    fn create(parent: HWND, handlers: MenuHandlers) -> Result<MenuOwner, PlatformError> {
        let class: Vec<u16> = "Locate64ShellMenuOwner".encode_utf16().chain([0]).collect();
        // SAFETY: a null module name is this executable.
        let instance = unsafe { GetModuleHandleW(null()) };
        // The class is registered once; a failure is kept and reported by every call.
        static REGISTERED: std::sync::OnceLock<Result<(), u32>> = std::sync::OnceLock::new();
        let registered = REGISTERED.get_or_init(|| {
            // SAFETY: plain data; the class name outlives the call and the
            // procedure is `'static`; `GetLastError` reads this thread's error.
            unsafe {
                let mut class_info: WNDCLASSEXW = std::mem::zeroed();
                class_info.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
                class_info.lpfnWndProc = Some(owner_proc);
                class_info.hInstance = instance;
                class_info.lpszClassName = class.as_ptr();
                if RegisterClassExW(&class_info) == 0 {
                    return Err(GetLastError());
                }
                Ok(())
            }
        });
        if let Err(code) = registered {
            return Err(win_error(*code));
        }
        let handlers = Box::new(handlers);
        // SAFETY: valid class name; a popup window that is never shown.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                parent,
                null_mut(),
                instance,
                null(),
            )
        };
        if hwnd.is_null() {
            // SAFETY: reads this thread's last error, set by the failed call above.
            return Err(win_error(unsafe { GetLastError() }));
        }
        // SAFETY: `handlers` lives as long as the window (`drop` destroys it first).
        unsafe {
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                &*handlers as *const MenuHandlers as isize,
            )
        };
        Ok(MenuOwner {
            hwnd,
            _handlers: handlers,
        })
    }
}

impl Drop for MenuOwner {
    fn drop(&mut self) {
        // SAFETY: the window is ours; destroyed once, before its handlers go.
        unsafe { DestroyWindow(self.hwnd) };
    }
}

/// Shows the Explorer menu for `request.paths` and runs the chosen command.
pub(super) fn show(request: &ShellMenuRequest<'_>) -> Result<(), PlatformError> {
    let paths: Vec<&Path> = request.paths.iter().map(|p| p.as_path()).collect();
    for path in &paths {
        check_exists(path)?;
    }
    // The menu is for one folder's files: never for a subset of what was asked about.
    if group_by_parent(&paths).len() != 1 {
        return Err(PlatformError::Failed);
    }
    let pidls: Vec<Pidl> = paths
        .iter()
        .map(|f| Pidl::parse(f))
        .collect::<Result<_, _>>()?;
    let first = pidls.first().ok_or(PlatformError::Failed)?;
    let mut folder: *mut c_void = null_mut();
    let mut last: *mut ITEMIDLIST = null_mut();
    // SAFETY: `first` is a valid absolute list; `folder` receives an owned IShellFolder.
    let hr = unsafe { SHBindToParent(first.as_ptr(), &IID_ISHELLFOLDER, &mut folder, &mut last) };
    if hr < 0 || folder.is_null() {
        return Err(PlatformError::Failed);
    }
    let folder = ComPtr::new(folder);
    // The last ID of each absolute list names the item inside the folder.
    // SAFETY: the lists stay valid while `pidls` is alive.
    let mut children: Vec<*mut ITEMIDLIST> = pidls
        .iter()
        .map(|p| unsafe { ILFindLastID(p.as_ptr()) })
        .collect();
    let owner_window = request.window as HWND;
    // SAFETY: plain data.
    let mut definition: DEFCONTEXTMENU = unsafe { std::mem::zeroed() };
    definition.hwnd = owner_window;
    definition.psf = folder.as_ptr();
    definition.cidl = children.len() as u32;
    definition.apidl = children.as_mut_ptr();
    let mut raw: *mut c_void = null_mut();
    // SAFETY: `definition` points at `folder` and `children`, alive for the call.
    let hr = unsafe { SHCreateDefaultContextMenu(&definition, &IID_ICONTEXTMENU, &mut raw) };
    if hr < 0 || raw.is_null() {
        return Err(PlatformError::Failed);
    }
    let menu_object = ComPtr::new(raw);

    // SAFETY: plain FFI; the menu is destroyed below on every path.
    let hmenu = unsafe { CreatePopupMenu() };
    if hmenu.is_null() {
        return Err(PlatformError::Failed);
    }
    let result = run_menu(&menu_object, hmenu, request, owner_window);
    // SAFETY: the menu is ours.
    unsafe { DestroyMenu(hmenu) };
    result
}

fn run_menu(
    menu_object: &ComPtr,
    hmenu: windows_sys::Win32::UI::WindowsAndMessaging::HMENU,
    request: &ShellMenuRequest<'_>,
    owner_window: HWND,
) -> Result<(), PlatformError> {
    type QueryContextMenu =
        unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32, u32, u32) -> i32;
    // SAFETY: slot 3 of IContextMenu is QueryContextMenu.
    let query = unsafe { menu_object.slot::<QueryContextMenu>(3) };
    // SAFETY: `menu_object` is live; `hmenu` is an empty popup menu.
    let hr = unsafe {
        query(
            menu_object.as_ptr(),
            hmenu,
            0,
            ID_FIRST,
            ID_LAST,
            query_flags(request.extended),
        )
    };
    if hr < 0 {
        return Err(PlatformError::Failed);
    }
    let owner = MenuOwner::create(owner_window, MenuHandlers::of(menu_object))?;
    let mut point = POINT {
        x: request.at.x,
        y: request.at.y,
    };
    if !owner_window.is_null() {
        // SAFETY: `owner_window` is the main window; `point` is a valid in/out point.
        unsafe { ClientToScreen(owner_window, &mut point) };
    }
    // SAFETY: the owner window and the menu are live; the modal loop sends
    // the owner-draw messages to `owner_proc`.
    let chosen = unsafe {
        TrackPopupMenuEx(
            hmenu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            owner.hwnd,
            null(),
        )
    };
    if chosen <= 0 {
        return Ok(()); // dismissed
    }
    invoke(menu_object, chosen as u32 - ID_FIRST, owner_window, point)
}

/// The `fMask` of an invoke: unicode verbs, the pointer position, and the
/// modifier keys held.
fn invoke_mask(shift: bool, control: bool) -> u32 {
    SEE_MASK_UNICODE
        | CMIC_MASK_PTINVOKE
        | if shift { CMIC_MASK_SHIFT_DOWN } else { 0 }
        | if control { CMIC_MASK_CONTROL_DOWN } else { 0 }
}

/// Whether the virtual key `key` is down now.
fn key_down(key: u16) -> bool {
    // SAFETY: plain FFI on a key code.
    unsafe { GetKeyState(i32::from(key)) < 0 }
}

/// Runs command `offset` (the menu id less [`ID_FIRST`]) of the menu.
fn invoke(
    menu_object: &ComPtr,
    offset: u32,
    window: HWND,
    point: POINT,
) -> Result<(), PlatformError> {
    // SAFETY: plain data.
    let mut info: CMINVOKECOMMANDINFOEX = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32;
    // A verb that is a small integer is an offset (MAKEINTRESOURCE).
    // The keys as they are now, not as they were at the right-click: Delete
    // with Shift held at the click must not delete for good unless Shift is
    // still held when the command is chosen.
    info.fMask = invoke_mask(key_down(VK_SHIFT), key_down(VK_CONTROL));
    info.hwnd = window;
    info.lpVerb = offset as usize as *const u8;
    info.lpVerbW = offset as usize as *const u16;
    info.nShow = SW_SHOWNORMAL;
    info.ptInvoke = point;
    type InvokeCommand =
        unsafe extern "system" fn(*mut c_void, *const CMINVOKECOMMANDINFOEX) -> i32;
    // SAFETY: slot 4 of IContextMenu is InvokeCommand, which takes a
    // CMINVOKECOMMANDINFO or, as here, its EX form (`cbSize` says which).
    let invoke = unsafe { menu_object.slot::<InvokeCommand>(4) };
    // SAFETY: `menu_object` is live; `info` is fully initialised.
    let hr = unsafe { invoke(menu_object.as_ptr(), &info) };
    if hr >= 0 {
        Ok(())
    } else {
        Err(PlatformError::Failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Shell::CMF_CANRENAME;

    #[test]
    fn only_the_menu_messages_the_shell_draws_are_forwarded() {
        for message in [WM_INITMENUPOPUP, WM_MEASUREITEM, WM_DRAWITEM, WM_MENUCHAR] {
            assert!(belongs_to_the_shell(message), "{message}");
        }
        // WM_PAINT, WM_CLOSE, WM_MENUSELECT.
        for message in [0x000F, 0x0010, 0x011F] {
            assert!(!belongs_to_the_shell(message), "{message}");
        }
    }

    #[test]
    fn the_modifiers_held_when_the_command_is_chosen_go_to_the_shell() {
        let none = invoke_mask(false, false);
        assert_eq!(none & (CMIC_MASK_SHIFT_DOWN | CMIC_MASK_CONTROL_DOWN), 0);
        assert_eq!(
            invoke_mask(true, false) & CMIC_MASK_SHIFT_DOWN,
            CMIC_MASK_SHIFT_DOWN
        );
        assert_eq!(invoke_mask(true, false) & CMIC_MASK_CONTROL_DOWN, 0);
        assert_eq!(
            invoke_mask(false, true) & CMIC_MASK_CONTROL_DOWN,
            CMIC_MASK_CONTROL_DOWN
        );
        assert_eq!(invoke_mask(false, true) & CMIC_MASK_SHIFT_DOWN, 0);
    }

    #[test]
    fn shift_adds_the_extended_verbs() {
        assert_eq!(query_flags(false) & CMF_EXTENDEDVERBS, 0);
        assert_eq!(query_flags(true) & CMF_EXTENDEDVERBS, CMF_EXTENDEDVERBS);
        assert_eq!(query_flags(true) & CMF_CANRENAME, 0);
    }

    #[test]
    fn files_of_one_folder_are_one_group_whatever_the_path_spelling() {
        let a = Path::new("C:\\a\\1.txt");
        let b = Path::new("C:\\b\\1.txt");
        let c = Path::new("c:/A/2.txt");
        assert_eq!(group_by_parent(&[a, c]).len(), 1);
        assert_eq!(group_by_parent(&[a, b, c]).len(), 2);
    }
}
