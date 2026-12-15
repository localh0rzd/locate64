//! Helper processes (ffmpeg, the SVG renderer): finding their executables
//! and running them under a deadline. Hostile files are parsed in these, so
//! each runs with an empty environment and is killed and reaped at the
//! deadline: on unix in its own process group and under resource limits it
//! sets on itself, on Windows alone in a Job Object (`run_in_job`).
use std::path::PathBuf;
#[cfg(any(unix, windows))]
use std::time::Duration;
use std::time::Instant;

/// Starts reading `child`'s stdout, at most `max_out` bytes (one more is
/// read, so that too much shows); the bytes arrive on the returned channel
/// once the pipe ends.
#[cfg(any(unix, windows))]
fn collect_stdout(
    child: &mut std::process::Child,
    max_out: usize,
) -> Option<std::sync::mpsc::Receiver<Vec<u8>>> {
    use std::io::Read;
    let mut stdout = child.stdout.take()?;
    let (sender, collected) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut stdout).take(max_out as u64 + 1).read_to_end(&mut buf);
        let _ = sender.send(buf);
    });
    Some(collected)
}

/// The exit status of `child`, or `None` when it is still running at
/// `deadline` (it is then left running).
#[cfg(any(unix, windows))]
fn wait_until(
    child: &mut std::process::Child,
    deadline: Instant,
) -> Option<std::process::ExitStatus> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => return None,
        }
    }
}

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
    let collected = collect_stdout(&mut child, max_out)?;
    let kill_group = || {
        // SAFETY: `kill` only sends a signal. The negative id names the
        // process group made for this child; it exists as long as the child
        // or anything it started does, which is the case this is for (a
        // group nobody is in gives ESRCH, and its id is not reused so soon).
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    };
    let status = wait_until(&mut child, deadline);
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

/// What a job-confined helper may use (see `run_in_job`).
#[cfg(windows)]
pub(crate) struct JobLimits {
    /// CPU time of the process, in seconds.
    pub cpu_seconds: u64,
    /// Committed memory of the process, in bytes.
    pub memory_bytes: u64,
}

/// A Job Object that kills what is in it when the last handle closes.
#[cfg(windows)]
pub(crate) struct Job(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this value and closed once.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[cfg(windows)]
impl Job {
    /// A job with `limits`, a single process allowed in it and
    /// kill-on-close.
    ///
    /// Not the same limits as on unix: `PerProcessUserTimeLimit` counts user
    /// time only (`RLIMIT_CPU` counts user and system time), and
    /// `ProcessMemoryLimit` caps committed memory (`RLIMIT_AS` caps the
    /// address space). Both are as decided; the deadline backs them up.
    fn new(limits: &JobLimits) -> Option<Job> {
        use windows_sys::Win32::System::JobObjects::*;
        Job::create(|info| {
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_TIME
                | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            // in units of 100 ns
            info.BasicLimitInformation.PerProcessUserTimeLimit =
                i64::try_from(limits.cpu_seconds.max(1).saturating_mul(10_000_000))
                    .unwrap_or(i64::MAX);
            info.BasicLimitInformation.ActiveProcessLimit = 1;
            info.ProcessMemoryLimit = usize::try_from(limits.memory_bytes).unwrap_or(usize::MAX);
        })
    }

    /// A job with no limit but this one: what is in it is killed when the
    /// last handle closes, so when this process dies.
    pub(crate) fn kill_on_close() -> Option<Job> {
        use windows_sys::Win32::System::JobObjects::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        Job::create(|info| {
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        })
    }

    fn create(
        configure: impl FnOnce(
            &mut windows_sys::Win32::System::JobObjects::JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        ),
    ) -> Option<Job> {
        use windows_sys::Win32::System::JobObjects::*;
        // SAFETY: plain calls; the info struct outlives the call and its size
        // is passed with it.
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return None;
            }
            let job = Job(handle);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            configure(&mut info);
            let set = SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                std::ptr::addr_of!(info).cast(),
                std::mem::size_of_val(&info) as u32,
            );
            (set != 0).then_some(job)
        }
    }

    /// Puts the process `handle` names in the job.
    pub(crate) fn assign(&self, handle: windows_sys::Win32::Foundation::HANDLE) -> bool {
        // SAFETY: the caller's handle is a valid process handle.
        unsafe {
            windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(self.0, handle) != 0
        }
    }
}

// SAFETY: a Job Object handle may be used and closed from any thread.
#[cfg(windows)]
unsafe impl Send for Job {}

/// Resumes the one thread of the process `pid`, which was created suspended.
#[cfg(windows)]
pub(crate) fn resume_main_thread(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};
    // SAFETY: the snapshot and thread handles are closed here; the entry
    // struct has its size set as the API wants.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut resumed = false;
        let mut more = Thread32First(snapshot, &mut entry) != 0;
        while more {
            if entry.th32OwnerProcessID == pid {
                let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                if !thread.is_null() {
                    resumed |= ResumeThread(thread) != u32::MAX;
                    CloseHandle(thread);
                }
            }
            more = Thread32Next(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        resumed
    }
}

/// Runs `command` as `run` does, but in a Job Object with `limits`, in which
/// it is the only process allowed: it is created suspended, put in the job
/// and only then resumed, so it never runs outside the limits. The
/// environment is empty but for `SystemRoot` (Windows needs it) and the
/// variables named in `forward`. `job_failed` is told why when the job could
/// not be made or the process not put in it.
#[cfg(windows)]
pub(crate) fn run_in_job(
    mut command: std::process::Command,
    forward: &[&str],
    limits: &JobLimits,
    deadline: Instant,
    max_out: usize,
    job_failed: &dyn Fn(&str),
) -> Option<(std::process::ExitStatus, Vec<u8>)> {
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW)
        .env_clear();
    for name in forward.iter().chain(&["SystemRoot"]) {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let Some(job) = Job::new(limits) else {
        job_failed("the job could not be created");
        return None;
    };
    let mut child = command.spawn().ok()?;
    let assigned = job.assign(child.as_raw_handle());
    if !assigned || !resume_main_thread(child.id()) {
        if !assigned {
            job_failed("the process could not be put in the job");
        }
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    let collected = collect_stdout(&mut child, max_out)?;
    let status = wait_until(&mut child, deadline);
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    drop(job);
    let out = collected.recv_timeout(Duration::from_secs(1)).ok();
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

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    /// Runs in a child of the test binary (hence `ignore`: it reads its
    /// mode from stdin): spins or allocates as the mode says, and does
    /// nothing otherwise.
    #[test]
    #[ignore = "run as a child by the tests below"]
    fn job_test_child() {
        let mut mode = String::new();
        std::io::stdin().read_line(&mut mode).unwrap();
        if mode.trim() == "spin" {
            loop {
                std::hint::black_box(0);
            }
        }
        if mode.trim() == "allocate" {
            let big = vec![1u8; 2 << 30];
            std::hint::black_box(&big);
        }
    }

    fn child(mode: &str) -> std::process::Command {
        use std::io::{Seek, Write};
        let mut stdin = tempfile::tempfile().unwrap();
        writeln!(stdin, "{mode}").unwrap();
        stdin.rewind().unwrap();
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--ignored",
                "--exact",
                "subprocess::windows_tests::job_test_child",
            ])
            .stdin(stdin);
        command
    }

    fn limits(cpu_seconds: u64) -> JobLimits {
        JobLimits {
            cpu_seconds,
            memory_bytes: 1 << 30,
        }
    }

    fn run_child(
        mode: &str,
        limits: &JobLimits,
        deadline: Instant,
    ) -> Option<(std::process::ExitStatus, Vec<u8>)> {
        run_in_job(child(mode), &[], limits, deadline, 1 << 20, &|why| {
            panic!("{why}")
        })
    }

    #[test]
    fn a_child_within_the_limits_runs_to_the_end() {
        let deadline = Instant::now() + Duration::from_secs(60);
        let (status, _) = run_child("none", &limits(30), deadline).unwrap();
        assert!(status.success());
    }

    #[test]
    fn a_child_over_the_cpu_limit_is_stopped_before_the_deadline() {
        let started = Instant::now();
        let deadline = started + Duration::from_secs(60);
        let result = run_child("spin", &limits(1), deadline);
        // stopped by the job (an exit status), not by the deadline (`None`)
        assert!(!result.expect("the job stops it").0.success());
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn a_child_over_the_memory_limit_is_stopped() {
        let deadline = Instant::now() + Duration::from_secs(60);
        let (status, _) = run_child("allocate", &limits(30), deadline).unwrap();
        assert!(!status.success());
    }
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
