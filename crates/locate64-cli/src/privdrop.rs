//! `PUID`/`PGID` support for the container image, which has no shell to
//! switch users with. When `serve` starts as root on Linux it drops
//! privileges before opening any Root or listening:
//! - with both `PUID` and `PGID` set, it first fixes the ownership of the data
//!   directory (only if the directory is not already owned by them) and then
//!   drops to that user and group;
//! - with neither set, it drops to the distroless `nonroot` user (65532)
//!   without touching any ownership.
//!
//! Anywhere else, or when not root, it does nothing.
use crate::Failure;
use std::path::Path;

/// The user and group to run as.
#[cfg(any(test, target_os = "linux"))]
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Target {
    pub uid: u32,
    pub gid: u32,
}

#[cfg(any(test, target_os = "linux"))]
impl Target {
    /// The distroless `nonroot` user, used when no `PUID`/`PGID` is given.
    pub const NONROOT: Target = Target {
        uid: 65532,
        gid: 65532,
    };
}

/// What to do when started as root.
#[cfg(any(test, target_os = "linux"))]
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Plan {
    pub target: Target,
    /// Hand the data directory over to `target` first (only when the user
    /// asked for a specific identity).
    pub chown: bool,
}

/// Decides from the effective uid and the `PUID`/`PGID` values what to do.
/// Only root drops. One variable without the other, or a non-number, is an
/// error.
#[cfg(any(test, target_os = "linux"))]
pub fn plan(euid: u32, puid: Option<&str>, pgid: Option<&str>) -> Result<Option<Plan>, String> {
    let requested = match (puid, pgid) {
        (None, None) => None,
        (Some(u), Some(g)) => {
            let number = |name: &str, text: &str| {
                text.trim()
                    .parse::<u32>()
                    .map_err(|_| format!("{name} must be a number, got {text:?}"))
            };
            Some(Target {
                uid: number("PUID", u)?,
                gid: number("PGID", g)?,
            })
        }
        _ => return Err("PUID and PGID must be set together".to_string()),
    };
    Ok((euid == 0).then_some(match requested {
        Some(target) => Plan {
            target,
            chown: true,
        },
        None => Plan {
            target: Target::NONROOT,
            chown: false,
        },
    }))
}

/// A warning to print when the requested identity still has root powers.
#[cfg(any(test, target_os = "linux"))]
pub fn root_warning(target: Target) -> Option<&'static str> {
    (target.uid == 0 || target.gid == 0)
        .then_some("warning: PUID or PGID is 0, so the Server keeps running with root privileges")
}

/// Entry point for `serve`: call before opening any Root or listening, and
/// before starting threads.
#[cfg(target_os = "linux")]
pub fn drop_if_requested(data_dir: &Path) -> Result<(), Failure> {
    let var = |k: &str| std::env::var(k).ok();
    // SAFETY: geteuid has no preconditions and cannot fail.
    let euid = unsafe { libc::geteuid() };
    let Some(plan) = plan(euid, var("PUID").as_deref(), var("PGID").as_deref()).map_err(Failure)?
    else {
        return Ok(());
    };
    let target = plan.target;
    if let Some(warning) = root_warning(target) {
        eprintln!("{warning}");
    }
    if plan.chown {
        std::fs::create_dir_all(data_dir)
            .map_err(|e| Failure(format!("cannot create {}: {e}", data_dir.display())))?;
        chown_tree(data_dir, target).map_err(|e| Failure(e.to_string()))?;
    }
    // The group must change while still root, and supplementary groups go first.
    // SAFETY: plain syscalls with valid arguments (a NULL list of length 0).
    let (groups, gid, uid) = unsafe {
        (
            libc::setgroups(0, std::ptr::null()),
            libc::setgid(target.gid),
            libc::setuid(target.uid),
        )
    };
    for (call, rc) in [("setgroups", groups), ("setgid", gid), ("setuid", uid)] {
        if rc != 0 {
            return Err(Failure(format!(
                "cannot drop privileges: {call} failed: {}",
                std::io::Error::last_os_error()
            )));
        }
    }
    Ok(())
}

/// No privilege drop outside Linux.
#[cfg(not(target_os = "linux"))]
pub fn drop_if_requested(_data_dir: &Path) -> Result<(), Failure> {
    Ok(())
}

#[cfg(target_os = "linux")]
#[derive(Debug)]
pub struct ChownError {
    pub path: std::path::PathBuf,
    pub source: std::io::Error,
}

#[cfg(target_os = "linux")]
impl std::fmt::Display for ChownError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cannot chown {}: {}", self.path.display(), self.source)
    }
}

/// Attaches `path` to an I/O error.
#[cfg(target_os = "linux")]
fn at(path: &Path) -> impl FnOnce(std::io::Error) -> ChownError {
    let path = path.to_path_buf();
    move |source| ChownError { path, source }
}

/// Opens the directory `name` relative to `dirfd` (`AT_FDCWD` for a path),
/// refusing to follow a symlink in the last component.
#[cfg(target_os = "linux")]
fn open_dir(dirfd: i32, name: &std::ffi::CStr) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    // SAFETY: valid descriptor (or AT_FDCWD) and NUL-terminated name.
    let raw = unsafe {
        libc::openat(
            dirfd,
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if raw < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: openat returned a fresh descriptor that nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(raw) })
}

#[cfg(target_os = "linux")]
use std::os::fd::OwnedFd;

/// Gives `dir` and everything under it to `target`, changing only what is not
/// already theirs (so a tree that is already right is only read), children
/// before the directory itself so that a failed or interrupted run leaves the
/// top looking unfinished only if some child failed. A `dir` that is itself a
/// symlink is refused. Walks with directory file descriptors and never follows symlinks.
/// Entries on another filesystem (mounts) are left alone, and so are regular
/// files with several hard links (a warning names them), since those inodes
/// may be shared with files outside the tree.
///
/// Recursion depth is bounded by the process's file descriptor limit: one
/// descriptor is held per level, so a tree too deep to walk ends in a
/// `ChownError` naming the path, not a crash.
#[cfg(target_os = "linux")]
pub fn chown_tree(dir: &Path, target: Target) -> Result<(), ChownError> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    if std::fs::symlink_metadata(dir)
        .map_err(at(dir))?
        .file_type()
        .is_symlink()
    {
        return Err(at(dir)(std::io::Error::other(
            "the data directory is a symlink; point it at the real directory",
        )));
    }
    let c_dir = std::ffi::CString::new(dir.as_os_str().as_bytes())
        .map_err(|e| at(dir)(std::io::Error::other(e)))?;
    let fd = open_dir(libc::AT_FDCWD, &c_dir).map_err(at(dir))?;
    let top = fstat(fd.as_raw_fd()).map_err(at(dir))?;
    walk(fd.as_raw_fd(), top.st_dev, dir, target)?;
    fchown_if_needed(fd.as_raw_fd(), &top, target).map_err(at(dir))
}

#[cfg(target_os = "linux")]
fn fstat(fd: i32) -> std::io::Result<libc::stat> {
    // SAFETY: an all-zero stat is a valid value of this plain-data struct.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `st` is a valid out pointer for the duration of the call.
    if unsafe { libc::fstat(fd, &mut st) } == 0 {
        Ok(st)
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(target_os = "linux")]
fn owned_by(st: &libc::stat, target: Target) -> bool {
    st.st_uid == target.uid && st.st_gid == target.gid
}

/// Chowns the open directory `fd`, whose current state is `st`, unless it is
/// already `target`'s.
#[cfg(target_os = "linux")]
fn fchown_if_needed(fd: i32, st: &libc::stat, target: Target) -> std::io::Result<()> {
    if owned_by(st, target) {
        return Ok(());
    }
    // SAFETY: plain syscall on an open descriptor.
    if unsafe { libc::fchown(fd, target.uid, target.gid) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// The names in the open directory `dirfd`, without `.` and `..`. A read error
/// is reported, not mistaken for the end of the directory.
#[cfg(target_os = "linux")]
fn list_dir(dirfd: i32, path: &Path) -> Result<Vec<std::ffi::CString>, ChownError> {
    // SAFETY: duplicating a valid descriptor; the duplicate is ours to hand on.
    let dup = unsafe { libc::fcntl(dirfd, libc::F_DUPFD_CLOEXEC, 0) };
    if dup < 0 {
        return Err(at(path)(std::io::Error::last_os_error()));
    }
    // SAFETY: `dup` is a valid directory descriptor; on success the stream
    // owns it and closedir below closes it, on failure we close it ourselves.
    let stream = unsafe { libc::fdopendir(dup) };
    if stream.is_null() {
        let e = std::io::Error::last_os_error();
        // SAFETY: fdopendir failed, so `dup` is still ours.
        unsafe { libc::close(dup) };
        return Err(at(path)(e));
    }
    let mut names = Vec::new();
    let mut failure = None;
    loop {
        // SAFETY: errno is thread-local; clearing it lets us tell the end of
        // the directory (NULL, errno 0) from a read error (NULL, errno set).
        unsafe { *libc::__errno_location() = 0 };
        // SAFETY: `stream` is open until closedir below.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() != Some(0) {
                failure = Some(at(path)(e));
            }
            break;
        }
        // SAFETY: d_name of a returned entry is NUL-terminated.
        let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name.to_bytes() != b"." && name.to_bytes() != b".." {
            names.push(name.to_owned());
        }
    }
    // SAFETY: `stream` is open and not used afterwards.
    unsafe { libc::closedir(stream) };
    match failure {
        Some(e) => Err(e),
        None => Ok(names),
    }
}

/// Chowns the entries of the open directory `dirfd` (not the directory itself).
#[cfg(target_os = "linux")]
fn walk(dirfd: i32, dev: u64, path: &Path, target: Target) -> Result<(), ChownError> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    for name in list_dir(dirfd, path)? {
        let child = path.join(std::ffi::OsStr::from_bytes(name.to_bytes()));
        // SAFETY: an all-zero stat is a valid value of this plain-data struct.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: valid descriptor, NUL-terminated name, valid out pointer.
        let rc = unsafe { libc::fstatat(dirfd, name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) };
        if rc != 0 {
            return Err(at(&child)(std::io::Error::last_os_error()));
        }
        if st.st_dev != dev {
            continue; // another filesystem: not ours to change
        }
        match st.st_mode & libc::S_IFMT {
            libc::S_IFDIR => {
                let fd = open_dir(dirfd, &name).map_err(at(&child))?;
                // The opened directory is what we act on; check it, not the
                // earlier lookup, in case it was swapped for a mount point.
                let opened = fstat(fd.as_raw_fd()).map_err(at(&child))?;
                if opened.st_dev != dev {
                    continue;
                }
                walk(fd.as_raw_fd(), dev, &child, target)?;
                fchown_if_needed(fd.as_raw_fd(), &opened, target).map_err(at(&child))?;
            }
            _ if owned_by(&st, target) => {}
            libc::S_IFREG if st.st_nlink > 1 => {
                eprintln!(
                    "warning: not changing the owner of {}: it has {} hard links",
                    child.display(),
                    st.st_nlink
                );
            }
            _ => {
                // SAFETY: as above; AT_SYMLINK_NOFOLLOW changes a symlink itself.
                let rc = unsafe {
                    libc::fchownat(
                        dirfd,
                        name.as_ptr(),
                        target.uid,
                        target.gid,
                        libc::AT_SYMLINK_NOFOLLOW,
                    )
                };
                if rc != 0 {
                    return Err(at(&child)(std::io::Error::last_os_error()));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_with_both_variables_drops_to_them() {
        assert_eq!(
            plan(0, Some("1000"), Some("100")),
            Ok(Some(Plan {
                target: Target {
                    uid: 1000,
                    gid: 100
                },
                chown: true
            }))
        );
    }

    #[test]
    fn root_without_variables_drops_to_nonroot_without_chown() {
        assert_eq!(
            plan(0, None, None),
            Ok(Some(Plan {
                target: Target {
                    uid: 65532,
                    gid: 65532
                },
                chown: false
            }))
        );
    }

    #[test]
    fn non_root_never_drops() {
        assert_eq!(plan(65532, Some("1000"), Some("1000")), Ok(None));
    }

    #[test]
    fn one_variable_alone_or_garbage_is_an_error() {
        assert!(plan(0, Some("1000"), None).is_err());
        assert!(plan(0, None, Some("1000")).is_err());
        assert!(plan(0, Some("bob"), Some("1000")).is_err());
        assert!(plan(0, Some("-1"), Some("1000")).is_err());
    }

    #[test]
    fn a_zero_puid_or_pgid_warns_that_root_is_kept() {
        let zero_uid = plan(0, Some("0"), Some("1000")).unwrap().unwrap().target;
        let zero_gid = plan(0, Some("1000"), Some("0")).unwrap().unwrap().target;
        assert!(root_warning(zero_uid).is_some());
        assert!(root_warning(zero_gid).is_some());
        assert!(
            root_warning(Target {
                uid: 1000,
                gid: 1000
            })
            .is_none()
        );
    }

    #[cfg(target_os = "linux")]
    mod linux {
        use super::super::*;
        use std::os::unix::fs::MetadataExt;
        use std::path::PathBuf;

        fn own(path: &Path) -> Target {
            let m = std::fs::symlink_metadata(path).unwrap();
            Target {
                uid: m.uid(),
                gid: m.gid(),
            }
        }

        /// Our uid with a supplementary group other than our own group, which
        /// an unprivileged process may chown to; None when there is no such group.
        fn other_group(dir: &Path) -> Option<Target> {
            let me = own(dir);
            let mut groups = [0 as libc::gid_t; 64];
            // SAFETY: the buffer has the declared length.
            let n = unsafe { libc::getgroups(64, groups.as_mut_ptr()) };
            groups[..n.max(0) as usize]
                .iter()
                .find(|&&g| g != me.gid)
                .map(|&gid| Target { uid: me.uid, gid })
        }

        fn is_root() -> bool {
            unsafe { libc::geteuid() == 0 }
        }

        #[test]
        fn a_child_is_fixed_even_when_the_top_directory_already_matches() {
            let dir = tempfile::tempdir().unwrap();
            let Some(other) = other_group(dir.path()) else {
                eprintln!("skipped: the user has no supplementary group to chown to");
                return;
            };
            let me = own(dir.path());
            std::fs::create_dir(dir.path().join("sub")).unwrap();
            std::fs::write(dir.path().join("sub/f"), "x").unwrap();
            chown_tree(&dir.path().join("sub"), other).unwrap();
            assert_eq!(own(&dir.path().join("sub")), other);
            chown_tree(dir.path(), me).unwrap();
            assert_eq!(own(&dir.path().join("sub")), me);
            assert_eq!(own(&dir.path().join("sub/f")), me);
        }

        #[test]
        fn a_data_dir_that_is_a_symlink_is_refused() {
            let dir = tempfile::tempdir().unwrap();
            let real = dir.path().join("real");
            std::fs::create_dir(&real).unwrap();
            let link: PathBuf = dir.path().join("link");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            let me = own(&real);
            assert!(chown_tree(&link, me).is_err());
        }

        #[test]
        fn the_top_directory_is_changed_last_so_a_failed_run_is_retried() {
            if is_root() {
                eprintln!("skipped: running as root, which can open the unreadable directory");
                return;
            }
            let dir = tempfile::tempdir().unwrap();
            let Some(target) = other_group(dir.path()) else {
                eprintln!("skipped: the user has no supplementary group to chown to");
                return;
            };
            let original = own(dir.path());
            let locked = dir.path().join("locked");
            std::fs::create_dir(&locked).unwrap();
            std::fs::set_permissions(&locked, std::os::unix::fs::PermissionsExt::from_mode(0o000))
                .unwrap();
            let e = chown_tree(dir.path(), target).unwrap_err();
            std::fs::set_permissions(&locked, std::os::unix::fs::PermissionsExt::from_mode(0o700))
                .unwrap();
            assert!(
                e.path.ends_with("locked"),
                "error names the failing path: {e}"
            );
            assert_eq!(own(dir.path()), original);
            // fixing the problem and running again finishes the job
            chown_tree(dir.path(), target).unwrap();
            assert_eq!(own(dir.path()), target);
            assert_eq!(own(&locked), target);
        }

        #[test]
        fn symlinks_inside_the_tree_are_not_followed() {
            let outside = tempfile::tempdir().unwrap();
            let Some(target) = other_group(outside.path()) else {
                eprintln!("skipped: the user has no supplementary group to chown to");
                return;
            };
            std::fs::write(outside.path().join("secret"), "x").unwrap();
            let original = own(&outside.path().join("secret"));
            let tree = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), tree.path().join("dirlink")).unwrap();
            std::os::unix::fs::symlink(outside.path().join("secret"), tree.path().join("filelink"))
                .unwrap();
            chown_tree(tree.path(), target).unwrap();
            assert_eq!(own(&outside.path().join("secret")), original);
            assert_eq!(own(outside.path()), original);
            assert_eq!(own(tree.path()), target);
            assert_eq!(own(&tree.path().join("filelink")), target); // the link itself
        }

        #[test]
        fn files_with_several_hard_links_are_left_alone() {
            let outside = tempfile::tempdir().unwrap();
            let Some(target) = other_group(outside.path()) else {
                eprintln!("skipped: the user has no supplementary group to chown to");
                return;
            };
            let shared = outside.path().join("shared");
            std::fs::write(&shared, "x").unwrap();
            let original = own(&shared);
            let tree = tempfile::tempdir().unwrap();
            std::fs::hard_link(&shared, tree.path().join("linked")).unwrap();
            std::fs::write(tree.path().join("plain"), "y").unwrap();
            chown_tree(tree.path(), target).unwrap();
            assert_eq!(own(&shared), original);
            assert_eq!(own(&tree.path().join("plain")), target);
        }
    }
}
