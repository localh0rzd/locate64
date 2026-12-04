//! The GUI is a Windows-subsystem program, so it starts with no console. Run
//! from a terminal, the command-line uses (`--help`, `--register-protocol`,
//! errors before the window opens) still print there: [`attach_parent`]
//! attaches to the parent's console and points stdout and stderr at it unless
//! they were redirected, and [`detach`] lets go of it once the window is about
//! to open, so Ctrl+C or closing the terminal later does not reach the GUI.

use crate::win32::wide;
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use windows_sys::Win32::Foundation::{
    CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, FreeConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE,
    STD_OUTPUT_HANDLE, SetStdHandle,
};

/// What [`attach_parent`] did, for [`detach`] to undo.
struct Attached {
    /// Our `CONOUT$` handle (0 when stdout and stderr were both redirected).
    console_out: isize,
    /// The std handle numbers pointed at `console_out`, with what they held.
    replaced: Vec<(STD_HANDLE, isize)>,
}

static ATTACHED: Mutex<Option<Attached>> = Mutex::new(None);

fn unusable(handle: HANDLE) -> bool {
    handle.is_null() || handle == INVALID_HANDLE_VALUE
}

/// Attaches to the parent's console, when it has one. Does nothing otherwise
/// (the Start menu, a link, the installer's hidden run).
pub fn attach_parent() {
    // SAFETY: plain FFI. Fails, changing nothing, when the parent has no console.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
        return;
    }
    // SAFETY: plain FFI on this process's own std handles.
    let missing: Vec<(STD_HANDLE, isize)> = [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
        .into_iter()
        .map(|which| (which, unsafe { GetStdHandle(which) }))
        .filter(|(_, handle)| unusable(*handle))
        .map(|(which, handle)| (which, handle as isize))
        .collect();
    let mut attached = Attached {
        console_out: 0,
        replaced: Vec::new(),
    };
    if !missing.is_empty() {
        // Read and write access: with write only, std's GetConsoleMode fails,
        // the handle is taken for a file, and non-ASCII text comes out garbled.
        // SAFETY: plain FFI; the name is NUL-terminated.
        let out = unsafe {
            CreateFileW(
                wide("CONOUT$").as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        if out != INVALID_HANDLE_VALUE {
            attached.console_out = out as isize;
            for (which, original) in missing {
                // SAFETY: plain FFI; `out` stays open until `detach`.
                if unsafe { SetStdHandle(which, out) } != 0 {
                    attached.replaced.push((which, original));
                }
            }
        }
    }
    *ATTACHED.lock().unwrap() = Some(attached);
}

/// Lets go of the console attached by [`attach_parent`]: the std handles go
/// back to what they were and the console is freed. Call it once the
/// command-line paths are past, before the window opens.
pub fn detach() {
    let Some(attached) = ATTACHED.lock().unwrap().take() else {
        return;
    };
    for (which, original) in attached.replaced {
        // SAFETY: plain FFI; restores the handle the process started with.
        unsafe { SetStdHandle(which, original as HANDLE) };
    }
    if attached.console_out != 0 {
        // SAFETY: the handle was opened by `attach_parent`, and no std handle uses it now.
        unsafe { CloseHandle(attached.console_out as HANDLE) };
    }
    // SAFETY: plain FFI.
    unsafe { FreeConsole() };
}
