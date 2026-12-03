//! Helper processes (ffmpeg, the SVG renderer): finding their executables
//! and running them under a deadline. Hostile files are parsed in these, so
//! each runs with an empty environment, in its own process group, and is
//! killed and reaped at the deadline.
use std::path::PathBuf;
#[cfg(unix)]
use std::time::Duration;
use std::time::Instant;

/// Whether `path` is a regular file somebody may execute.
fn is_executable(path: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// The absolute path of the executable `setting` names: a setting with a
/// slash is taken as it is (made absolute), a bare name is searched for in
/// the directories of `search` (the Server's `PATH`). It must be an
/// executable file.
pub(crate) fn resolve(setting: &str, search: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let found = if setting.contains('/') || cfg!(windows) {
        std::path::absolute(setting).ok()?
    } else {
        std::env::split_paths(&search?)
            .map(|dir| dir.join(setting))
            .find(|candidate| is_executable(candidate))?
    };
    is_executable(&found)
        .then(|| std::path::absolute(found).ok())
        .flatten()
}

/// Runs `command` to the end, collecting at most `max_out` bytes of stdout
/// (more is a failure), or kills it at `deadline`. `None` on a failure to
/// start, a timeout or too much output. The child gets an empty environment
/// but for the variables named in `forward`, when the Server has them set.
#[cfg(unix)]
pub(crate) fn run(
    mut command: std::process::Command,
    forward: &[&str],
    deadline: Instant,
    max_out: usize,
) -> Option<(std::process::ExitStatus, Vec<u8>)> {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    // its own process group, so that the kill reaches whatever it started
    // too (a wrapper script's children would otherwise keep the pipe open)
    command
        .env_clear()
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    for name in forward {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let mut child = command.spawn().ok()?;
    let pid = child.id() as i32;
    let mut stdout = child.stdout.take()?;
    let (sender, collected) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut stdout).take(max_out as u64 + 1).read_to_end(&mut buf);
        let _ = sender.send(buf);
    });
    let kill_group = || {
        // SAFETY: `kill` only sends a signal. The negative id names the
        // process group made for this child; it exists as long as the child
        // or anything it started does, which is the case this is for (a
        // group nobody is in gives ESRCH, and its id is not reused so soon).
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => break None,
        }
    };
    let grace = Duration::from_secs(1);
    let out = match status {
        None => {
            kill_group();
            let _ = child.kill();
            let _ = child.wait();
            collected.recv_timeout(grace).ok()
        }
        // the output ends when everyone holding the pipe has gone; a wrapper
        // that left a child behind holding it is killed at the deadline too
        Some(_) => collected
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .or_else(|_| {
                kill_group();
                collected.recv_timeout(grace)
            })
            .ok(),
    };
    let (status, out) = (status?, out?);
    (out.len() <= max_out).then_some((status, out))
}

#[cfg(not(unix))]
pub(crate) fn run(
    _command: std::process::Command,
    _forward: &[&str],
    _deadline: Instant,
    _max_out: usize,
) -> Option<(std::process::ExitStatus, Vec<u8>)> {
    None
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn file(dir: &std::path::Path, name: &str, mode: u32) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, b"").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    #[test]
    fn a_name_is_resolved_to_an_executable_file_made_absolute() {
        let dir = tempfile::tempdir().unwrap();
        let tool = file(dir.path(), "ffmpeg", 0o755);
        file(dir.path(), "plain", 0o644);
        let search = std::env::join_paths(["/nonexistent", dir.path().to_str().unwrap()]).ok();
        assert_eq!(resolve("ffmpeg", search.clone()), Some(tool.clone()));
        // present but not executable, and absent
        assert_eq!(resolve("plain", search.clone()), None);
        assert_eq!(resolve("other", search), None);
        assert_eq!(resolve("ffmpeg", None), None);
        // a path with a slash is not searched for, and must be executable too
        assert_eq!(resolve(tool.to_str().unwrap(), None), Some(tool));
        assert_eq!(
            resolve(dir.path().join("plain").to_str().unwrap(), None),
            None
        );
        assert_eq!(resolve("/nonexistent/ffmpeg", None), None);
    }
}
