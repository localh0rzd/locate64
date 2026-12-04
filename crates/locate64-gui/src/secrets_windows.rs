//! Windows Credential Manager as the API-token keychain: one generic
//! credential per Server URL, named `locate64:<url>`.

use crate::secrets::Keychain;
use std::ptr;
use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, FILETIME, GetLastError};
use windows_sys::Win32::Security::Credentials::{
    CRED_FLAGS, CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
};

/// The current user's Credential Manager vault.
pub struct WindowsKeychain;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn target(url: &str) -> Vec<u16> {
    wide(&format!("locate64:{url}"))
}

fn failed(what: &str, code: u32) -> String {
    format!("Credential Manager {what} failed (error {code})")
}

/// The calling thread's last error.
fn last_error() -> u32 {
    // SAFETY: reads the calling thread's last error.
    unsafe { GetLastError() }
}

impl Keychain for WindowsKeychain {
    fn get(&self, url: &str) -> Result<Option<String>, String> {
        let target = target(url);
        let mut found: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: `target` is NUL-terminated and `found` is a valid out pointer.
        let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) };
        if ok == 0 {
            let code = last_error();
            return if code == ERROR_NOT_FOUND {
                Ok(None)
            } else {
                Err(failed("read", code))
            };
        }
        // SAFETY: on success `found` points at a credential whose blob is
        // `CredentialBlobSize` bytes; it is freed once after copying.
        let secret = unsafe {
            let cred = &*found;
            let bytes = if cred.CredentialBlob.is_null() {
                &[][..]
            } else {
                std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize)
            };
            let text = String::from_utf8(bytes.to_vec());
            CredFree(found.cast());
            text
        };
        secret.map(Some).map_err(|e| e.to_string())
    }

    fn set(&self, url: &str, secret: &str) -> Result<(), String> {
        let mut target = target(url);
        let mut user = wide("locate64");
        let mut blob = secret.as_bytes().to_vec();
        if blob.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            return Err(format!(
                "the token is too long for Credential Manager ({} bytes, at most {CRED_MAX_CREDENTIAL_BLOB_SIZE})",
                blob.len()
            ));
        }
        let blob_size = blob.len() as u32;
        let credential = CREDENTIALW {
            Flags: 0 as CRED_FLAGS,
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            Comment: ptr::null_mut(),
            LastWritten: FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            },
            CredentialBlobSize: blob_size,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: ptr::null_mut(),
            TargetAlias: ptr::null_mut(),
            UserName: user.as_mut_ptr(),
        };
        // SAFETY: every pointer in `credential` outlives the call.
        if unsafe { CredWriteW(&credential, 0) } == 0 {
            return Err(failed("write", last_error()));
        }
        Ok(())
    }

    fn delete(&self, url: &str) -> Result<(), String> {
        let target = target(url);
        // SAFETY: `target` is NUL-terminated.
        if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            let code = last_error();
            return if code == ERROR_NOT_FOUND {
                Ok(())
            } else {
                Err(failed("delete", code))
            };
        }
        Ok(())
    }
}
