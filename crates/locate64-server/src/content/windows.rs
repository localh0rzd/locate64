//! The Windows `open_beneath`: every component is opened relative to the
//! handle of the one before it (`NtCreateFile` with a `RootDirectory`) with
//! `FILE_OPEN_REPARSE_POINT`, so a reparse point is opened as itself and the
//! handle can be looked at before anything is read through it. Names are
//! taken literally at the NT level: no DOS device names, no trimming of
//! trailing dots or spaces, no drive-relative forms.
use super::{OpenFailure, leaves_root_filesystem};
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
    FILE_SYNCHRONOUS_IO_NONALERT, FileAttributeTagInformation, FileNamesInformation,
    FileNormalizedNameInformation, NtCreateFile, NtQueryDirectoryFile, NtQueryInformationFile,
};
use windows_sys::Win32::Foundation::{HANDLE, OBJ_CASE_INSENSITIVE, UNICODE_STRING};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ACCESS_RIGHTS, FILE_ATTRIBUTE_OFFLINE,
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_GENERIC_READ, FILE_ID_INFO, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_DISK, FileIdInfo, GetFileInformationByHandle,
    GetFileInformationByHandleEx, GetFileType, SYNCHRONIZE,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

const STATUS_NO_MORE_FILES: i32 = 0x8000_0006_u32 as i32;
const STATUS_DELETE_PENDING: i32 = 0xC000_0056_u32 as i32;
const STATUS_NO_SUCH_FILE: i32 = 0xC000_000F_u32 as i32;
const STATUS_OBJECT_NAME_NOT_FOUND: i32 = 0xC000_0034_u32 as i32;
const STATUS_OBJECT_PATH_NOT_FOUND: i32 = 0xC000_003A_u32 as i32;
/// The status codes of a name that is not a usable file name or whose
/// component is not what was asked for: refused rather than failed.
const REFUSED: [i32; 8] = [
    0xC000_0033_u32 as i32, // OBJECT_NAME_INVALID
    0xC000_003B_u32 as i32, // OBJECT_PATH_SYNTAX_BAD
    0xC000_0103_u32 as i32, // NOT_A_DIRECTORY
    0xC000_00BA_u32 as i32, // FILE_IS_A_DIRECTORY
    0xC000_0279_u32 as i32, // IO_REPARSE_TAG_NOT_HANDLED
    0xC000_0280_u32 as i32, // REPARSE_POINT_NOT_RESOLVED
    0x8000_002D_u32 as i32, // STOPPED_ON_SYMLINK
    0xC000_0035_u32 as i32, // OBJECT_NAME_COLLISION
];

/// What to do with a handle opened as itself, from its attributes and
/// reparse tag.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Reparse {
    /// Not a reparse point: use the handle.
    Plain,
    /// A link (the scan indexes these as Link Entries) or a cloud
    /// placeholder that is not downloaded: never served.
    Refuse,
    /// Some other reparse point (a deduplicated file, a downloaded cloud
    /// file): open the name again normally and require the same file.
    Reopen,
}

/// A reparse tag is a name surrogate (symlink, junction, mounted folder)
/// when bit 29 is set.
const NAME_SURROGATE: u32 = 0x2000_0000;

/// `FILE_ATTRIBUTE_OFFLINE` is refused as well, as a conservative extension:
/// it marks data that lives in remote storage (hierarchical storage, older
/// cloud placeholders), and reading it would recall it.
pub(super) fn classify_reparse(attributes: u32, tag: u32) -> Reparse {
    // a cloud placeholder (OneDrive, cloud-files tags) that is not
    // downloaded yet says so with these attributes; opening it for reading
    // would start the download
    let recall = FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_OFFLINE;
    if attributes & recall != 0 {
        return Reparse::Refuse;
    }
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
        return Reparse::Plain;
    }
    if tag & NAME_SURROGATE != 0 {
        return Reparse::Refuse;
    }
    Reparse::Reopen
}

/// A segment that the NT-level open must never see: empty, `.`, `..`, or
/// holding a separator, a NUL or a `:` (on NTFS only an alternate data
/// stream can have one).
fn refused_segment(segment: &str) -> bool {
    segment.is_empty()
        || segment == "."
        || segment == ".."
        || segment.contains(['\\', '/', ':', '\0'])
}

fn failure(status: i32) -> OpenFailure {
    match status {
        // a file that is being deleted is as good as gone
        STATUS_OBJECT_NAME_NOT_FOUND | STATUS_OBJECT_PATH_NOT_FOUND | STATUS_DELETE_PENDING => {
            OpenFailure::Missing
        }
        s if REFUSED.contains(&s) => OpenFailure::Refused,
        // Access denied and sharing violations stay `Io` (500): no
        // `OpenFailure` says "exists but cannot be opened" without
        // misreporting it as a link or a missing file. The exclusion is
        // decided on handles that need no sharing or read access, so this
        // cannot tell a caller that an excluded name exists.
        _ => OpenFailure::Io,
    }
}

/// The rights of a handle that only looks: no data and no listing, so a
/// locked or unreadable file still opens and an excluded one is never read.
const LOOK: FILE_ACCESS_RIGHTS = FILE_READ_ATTRIBUTES | SYNCHRONIZE;

/// The rights the walk needs on a handle it keeps.
fn keep(directory: bool) -> FILE_ACCESS_RIGHTS {
    if directory {
        FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE
    } else {
        FILE_GENERIC_READ
    }
}

/// Opens `name` inside the folder `parent`, as itself when `as_itself`.
fn open_at(
    parent: HANDLE,
    name: &str,
    directory: bool,
    access: FILE_ACCESS_RIGHTS,
    as_itself: bool,
) -> Result<OwnedHandle, OpenFailure> {
    let wide: Vec<u16> = name.encode_utf16().collect();
    let bytes = u16::try_from(wide.len() * 2).map_err(|_| OpenFailure::Refused)?;
    let object_name = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: wide.as_ptr().cast_mut(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: std::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent,
        ObjectName: &object_name,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: std::ptr::null(),
        SecurityQualityOfService: std::ptr::null(),
    };
    let mut options = FILE_SYNCHRONOUS_IO_NONALERT
        | if directory {
            FILE_DIRECTORY_FILE
        } else {
            FILE_NON_DIRECTORY_FILE
        };
    if as_itself {
        options |= FILE_OPEN_REPARSE_POINT;
    }
    let mut handle: HANDLE = std::ptr::null_mut();
    let mut status_block = IO_STATUS_BLOCK::default();
    // SAFETY: all pointers refer to locals that outlive the call; `wide`
    // holds the name `object_name` points at.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access,
            &attributes,
            &mut status_block,
            std::ptr::null(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            options,
            std::ptr::null(),
            0,
        )
    };
    if status < 0 {
        return Err(failure(status));
    }
    // SAFETY: the call succeeded, so `handle` is a new handle nobody owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle as RawHandle) })
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    handle.as_raw_handle() as HANDLE
}

/// The attributes and reparse tag of an open handle.
fn attributes_and_tag(handle: &OwnedHandle) -> Option<FILE_ATTRIBUTE_TAG_INFO> {
    let mut value = FILE_ATTRIBUTE_TAG_INFO::default();
    let mut status_block = IO_STATUS_BLOCK::default();
    // SAFETY: `value` is writable for the size passed.
    let status = unsafe {
        NtQueryInformationFile(
            raw(handle),
            &mut status_block,
            (&mut value as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
            std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            FileAttributeTagInformation,
        )
    };
    (status >= 0).then_some(value)
}

/// The volume and the file of an open handle.
fn identity(handle: &OwnedHandle) -> Option<(u64, u128)> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: `info` is writable for the size passed.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            raw(handle),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if ok != 0 {
        return Some((
            info.VolumeSerialNumber,
            u128::from_le_bytes(info.FileId.Identifier),
        ));
    }
    // a file system without 128-bit file IDs
    // SAFETY: an all-zero BY_HANDLE_FILE_INFORMATION is valid; the call
    // fills it.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is writable and the handle is open.
    if unsafe { GetFileInformationByHandle(raw(handle), &mut info) } == 0 {
        return None;
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Some((u64::from(info.dwVolumeSerialNumber), u128::from(index)))
}

/// UTF-16 text from little-endian bytes.
fn utf16_from(bytes: &[u8]) -> Option<String> {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    String::from_utf16(&units).ok()
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    let word = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(word.try_into().ok()?) as usize)
}

/// The bytes of a name: a byte length at `length_at`, the name at `name_at`,
/// both checked against what the call filled in.
fn name_at(bytes: &[u8], length_at: usize, name_at: usize) -> Option<&[u8]> {
    let length = u32_at(bytes, length_at)?;
    bytes.get(name_at..name_at.checked_add(length)?)
}

/// The name an open handle has on disk: the last component of its
/// normalized name, so a short (8.3) name or another spelling of the case
/// comes back as the long name stored in the folder.
fn disk_name(handle: &OwnedHandle) -> Option<String> {
    // FILE_NAME_INFORMATION: a byte length, then the UTF-16 path
    let mut buffer = vec![0u32; 16 * 1024];
    let mut status_block = IO_STATUS_BLOCK::default();
    // SAFETY: the buffer is writable for the length passed.
    let status = unsafe {
        NtQueryInformationFile(
            raw(handle),
            &mut status_block,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 4) as u32,
            FileNormalizedNameInformation,
        )
    };
    if status < 0 {
        // a file system without normalized names: every request fails
        // closed, so say why once
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| {
            tracing::warn!(
                "warning: content: this file system cannot give normalized file names                  (status {status:#x}); its files cannot be served"
            );
        });
        return None;
    }
    let filled = status_block.Information.min(buffer.len() * 4);
    // SAFETY: `filled` bytes of the buffer are initialized (it is zeroed).
    let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), filled) };
    let path = utf16_from(name_at(bytes, 0, 4)?)?;
    path.rsplit('\\').next().map(str::to_string)
}

/// The names in the folder whose NFC form is `wanted`.
fn nfc_matches(dir: &OwnedHandle, wanted: &str) -> Result<Vec<String>, OpenFailure> {
    let mut found = Vec::new();
    let mut buffer = vec![0u64; 8 * 1024];
    let mut restart = true;
    loop {
        let mut status_block = IO_STATUS_BLOCK::default();
        // SAFETY: the buffer is writable for the length passed.
        let status = unsafe {
            NtQueryDirectoryFile(
                raw(dir),
                std::ptr::null_mut(),
                None,
                std::ptr::null(),
                &mut status_block,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 8) as u32,
                FileNamesInformation,
                false,
                std::ptr::null(),
                restart,
            )
        };
        restart = false;
        if status == STATUS_NO_MORE_FILES || status == STATUS_NO_SUCH_FILE {
            return Ok(found);
        }
        if status < 0 {
            return Err(OpenFailure::Io);
        }
        let filled = status_block.Information.min(buffer.len() * 8);
        // SAFETY: `filled` bytes of the buffer are initialized (it is zeroed).
        let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), filled) };
        // FILE_NAMES_INFORMATION records: next offset, file index, name
        // length in bytes, name; every length is checked against what the
        // call filled in
        let mut offset = 0usize;
        loop {
            let next = u32_at(bytes, offset).ok_or(OpenFailure::Io)?;
            let name = name_at(bytes, offset + 8, offset + 12).ok_or(OpenFailure::Io)?;
            if let Some(name) = utf16_from(name)
                && name != "."
                && name != ".."
                && locate64_core::nfc(&name) == wanted
            {
                found.push(name);
            }
            if next == 0 {
                break;
            }
            offset = offset.checked_add(next).ok_or(OpenFailure::Io)?;
        }
    }
}

/// Opens `segment` in `dir` to look at it only; a missing exact name falls
/// back to the one name with the same NFC form.
fn look_at(dir: &OwnedHandle, segment: &str, last: bool) -> Result<OwnedHandle, OpenFailure> {
    match open_at(raw(dir), segment, !last, LOOK, true) {
        Err(OpenFailure::Missing) => {
            let mut matches = nfc_matches(dir, &locate64_core::nfc(segment))?;
            if matches.len() > 1 {
                return Err(OpenFailure::Refused);
            }
            let name = matches.pop().ok_or(OpenFailure::Missing)?;
            open_at(raw(dir), &name, !last, LOOK, true)
        }
        other => other,
    }
}

pub(super) fn open_beneath(
    root: &locate64_core::RootDef,
    one_filesystem: bool,
    segments: &[&str],
) -> Result<File, OpenFailure> {
    if segments.iter().any(|s| refused_segment(s)) {
        return Err(OpenFailure::Refused);
    }
    // the Root's own path may be a link: it is the Admin's
    let root_file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(root.scan_path())
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => OpenFailure::Missing,
            _ => OpenFailure::Io,
        })?;
    let mut dir = OwnedHandle::from(root_file);
    let (root_volume, _) = identity(&dir).ok_or(OpenFailure::Io)?;
    let mut relative = String::new();
    for (i, segment) in segments.iter().enumerate() {
        let last = i + 1 == segments.len();
        // Each component is first opened as itself with rights that read
        // nothing, so that whatever is refused (a link, a cloud placeholder,
        // an excluded name, another volume) is refused without its data
        // being touched and without an access error telling it exists.
        let probe = look_at(&dir, segment, last)?;
        let info = attributes_and_tag(&probe).ok_or(OpenFailure::Io)?;
        let reparse = classify_reparse(info.FileAttributes, info.ReparseTag);
        if reparse == Reparse::Refuse {
            return Err(OpenFailure::Refused);
        }
        // the name on disk, which is what the scan matched its exclusions
        // on (they ignore case here, ADR-0011)
        let name = disk_name(&probe).ok_or(OpenFailure::Missing)?;
        if !relative.is_empty() {
            relative.push('/');
        }
        relative.push_str(&name);
        if root.excludes(&relative, !last) {
            return Err(OpenFailure::Missing);
        }
        let (volume, file) = identity(&probe).ok_or(OpenFailure::Io)?;
        if last {
            // SAFETY: the handle is open.
            if unsafe { GetFileType(raw(&probe)) } != FILE_TYPE_DISK {
                return Err(OpenFailure::Refused);
            }
        } else if leaves_root_filesystem(one_filesystem, root_volume, volume) {
            return Err(OpenFailure::Missing);
        }
        // Then the handle that is kept, from the same folder: as itself
        // unless it is another kind of reparse point, and it must be the
        // file that was looked at. A reparse point that is not a name
        // surrogate is opened here the normal way, which would follow a link
        // swapped in since the probe; the file ID compare below is what
        // keeps such a swap from serving anything outside the Root.
        let kept = open_at(
            raw(&dir),
            &name,
            !last,
            keep(!last),
            reparse == Reparse::Plain,
        )?;
        if identity(&kept) != Some((volume, file)) {
            return Err(OpenFailure::Refused);
        }
        let info = attributes_and_tag(&kept).ok_or(OpenFailure::Io)?;
        let now = classify_reparse(info.FileAttributes, info.ReparseTag);
        // a plain file must still be plain, whatever it has become since
        if now == Reparse::Refuse || (reparse == Reparse::Plain && now != Reparse::Plain) {
            return Err(OpenFailure::Refused);
        }
        dir = kept;
    }
    Ok(File::from(dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYMLINK: u32 = 0xA000_000C;
    const MOUNT_POINT: u32 = 0xA000_0003;
    const DEDUP: u32 = 0x8000_0013;
    const CLOUD: u32 = 0x9000_001A;
    const ONEDRIVE: u32 = 0x8000_0021;
    const REPARSE: u32 = FILE_ATTRIBUTE_REPARSE_POINT;

    #[test]
    fn name_surrogates_are_refused() {
        assert_eq!(classify_reparse(REPARSE, SYMLINK), Reparse::Refuse);
        assert_eq!(classify_reparse(REPARSE, MOUNT_POINT), Reparse::Refuse);
    }

    #[test]
    fn plain_files_are_used_and_other_reparse_points_are_reopened() {
        assert_eq!(classify_reparse(0x20, 0), Reparse::Plain);
        assert_eq!(classify_reparse(REPARSE, DEDUP), Reparse::Reopen);
    }

    #[test]
    fn cloud_placeholders_are_refused_until_downloaded() {
        for tag in [CLOUD, ONEDRIVE] {
            let online_only = REPARSE | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
            assert_eq!(classify_reparse(online_only, tag), Reparse::Refuse);
            let on_open = REPARSE | FILE_ATTRIBUTE_RECALL_ON_OPEN;
            assert_eq!(classify_reparse(on_open, tag), Reparse::Refuse);
            let offline = REPARSE | FILE_ATTRIBUTE_OFFLINE;
            assert_eq!(classify_reparse(offline, tag), Reparse::Refuse);
            // downloaded: served
            assert_eq!(classify_reparse(REPARSE, tag), Reparse::Reopen);
        }
        // the attribute alone is enough
        assert_eq!(
            classify_reparse(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, 0),
            Reparse::Refuse
        );
    }

    #[test]
    fn segments_with_separators_streams_or_dots_are_refused() {
        for bad in ["", ".", "..", "a\\b", "a/b", "a:b", "a:b:$DATA", "a\0"] {
            assert!(refused_segment(bad), "{bad:?}");
        }
        for ok in ["a", "a b", "a.", "...", "caf\u{e9}.txt", "CON"] {
            assert!(!refused_segment(ok), "{ok:?}");
        }
    }
}
