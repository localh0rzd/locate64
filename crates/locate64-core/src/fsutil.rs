//! Native-only file helpers shared by Update and the Folder size cache.

use std::path::{Path, PathBuf};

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
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let tmp = with_suffix(
        path,
        &format!(
            ".tmp.{}.{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ),
    );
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
