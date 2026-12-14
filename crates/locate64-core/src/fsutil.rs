//! Native-only file helpers: the Index writers' `atomic_write` and the
//! user-file writer `replace_user_file` (config, tokens), which also controls
//! permissions and follows symlinks.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// `path` with `suffix` appended to its final component.
pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    p.into()
}

/// Whether `name` is a temporary file of a write to the file called `file`:
/// exactly what [`atomic_write`] produces (`<file>.tmp.<pid>.<n>`), or the
/// bare `<file>.tmp` older versions left behind. Other files that merely
/// start the same way (another Database's) do not match.
fn is_tmp_of(name: &str, file: &str) -> bool {
    let Some(rest) = name.strip_prefix(file).and_then(|r| r.strip_prefix(".tmp")) else {
        return false;
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    rest.is_empty()
        || rest
            .strip_prefix('.')
            .and_then(|r| r.split_once('.'))
            .is_some_and(|(pid, n)| digits(pid) && digits(n))
}

/// Removes leftover temporary files of writes to `path`.
pub(crate) fn remove_tmp_debris(path: &Path) {
    let (Some(dir), Some(file)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return;
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        if is_tmp_of(&entry.file_name().to_string_lossy(), file) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Writes `bytes` to `path` so that readers see either the old file or the
/// whole new one: to a temporary file unique to this writer, synced, then
/// renamed into place. Concurrent writers cannot interleave. The temporary
/// file is removed on failure.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = with_suffix(path, &format!(".tmp.{}", tmp_id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)?;
        #[cfg(unix)]
        if let Some(dir) = path.parent() {
            let dir = if dir.as_os_str().is_empty() {
                Path::new(".")
            } else {
                dir
            };
            std::fs::File::open(dir)?.sync_all()?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// The permissions the written file gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteMode {
    /// Owner-only (`0600`), whatever the replaced file had.
    Private,
    /// Those of the file being replaced; owner-only for a new file.
    KeepExisting,
}

/// `<pid>.<n>`, unique to one write in this process.
fn tmp_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}.{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// Crash-safe replacement for files users own (config, tokens): a unique
/// sibling temp file, synced, renamed over the target, directory synced.
/// Replaces `path` (or, if it is a symlink, its target) with `contents`.
pub fn replace_user_file(path: &Path, contents: &[u8], mode: WriteMode) -> std::io::Result<()> {
    replace_checked(path, contents, mode, None).map(|_| ())
}

fn replace_checked(
    path: &Path,
    contents: &[u8],
    mode: WriteMode,
    base: Option<&str>,
) -> std::io::Result<Replaced> {
    let target: PathBuf = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = target
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&dir)?;
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{name}.tmp.{}", tmp_id()));
    let result = write_and_rename(&tmp, &target, &dir, contents, mode, base);
    if !matches!(result, Ok(Replaced::Done)) {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// What [`replace_user_file_if_unchanged`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Replaced {
    /// The file held the expected text and now holds the new one.
    Done,
    /// The file held other text: nothing was written, this is its text.
    Changed(String),
}

/// Like [`replace_user_file`], but only when the file still holds `base`:
/// the text the caller planned `contents` on. A file that does not exist
/// reads as the empty text, so `""` is the base of a first write; a missing
/// file under a base that is not empty (an editor replacing it in two steps)
/// is an error of kind `NotFound`, not a text to merge with. When the file
/// holds anything else nothing is written and its current text is reported
/// instead. A file that is not valid UTF-8 is an error of kind `InvalidData`:
/// there is no text to report.
///
/// The temporary file is complete (and synced, which is the slow part) before
/// the file is compared, and the rename follows the comparison at once. They
/// are still two steps: a process that replaces the file in that tiny window
/// loses its edit. Closing it needs a lock the other editors would have to
/// take too; this shrinks the loss from the config poller's 1 to 2 s to that.
pub fn replace_user_file_if_unchanged(
    path: &Path,
    base: &str,
    contents: &[u8],
    mode: WriteMode,
) -> std::io::Result<Replaced> {
    replace_checked(path, contents, mode, Some(base))
}

fn write_and_rename(
    tmp: &Path,
    target: &Path,
    dir: &Path,
    contents: &[u8],
    mode: WriteMode,
    base: Option<&str>,
) -> std::io::Result<Replaced> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(tmp)?;
    if mode == WriteMode::KeepExisting
        && let Ok(existing) = std::fs::metadata(target)
    {
        file.set_permissions(existing.permissions())?;
    }
    file.write_all(contents)?;
    file.sync_all()?;
    drop(file);
    if let Some(base) = base {
        let current = match std::fs::read(target) {
            Ok(bytes) => String::from_utf8(bytes)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && base.is_empty() => String::new(),
            Err(e) => return Err(e),
        };
        if current != base {
            return Ok(Replaced::Changed(current));
        }
    }
    std::fs::rename(tmp, target)?;
    #[cfg(unix)]
    std::fs::File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(Replaced::Done)
}
