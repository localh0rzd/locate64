//! Whether the systemd Service's dynamic user can run a binary: it owns
//! nothing and belongs to no group of its own, so it gets the "other" permission
//! bits along the whole path, or the group bits of a directory or file that
//! belongs to the `--group` group. (ACLs are not looked at.)
#![cfg_attr(not(unix), allow(dead_code))]
use crate::Failure;
use std::path::PathBuf;

/// One component of the path, from `/` down to the binary.
#[derive(Debug, Clone)]
pub(crate) struct Step {
    pub(crate) path: PathBuf,
    pub(crate) mode: u32,
    pub(crate) gid: u32,
    pub(crate) is_dir: bool,
}

const EXECUTE: u32 = 0o1;
const READ_EXECUTE: u32 = 0o5;

/// The first step the dynamic user cannot pass: a directory needs execute, the
/// binary read and execute.
pub(crate) fn first_blocked(steps: &[Step], group_gid: Option<u32>) -> Option<&Step> {
    steps.iter().find(|s| {
        let bits = if Some(s.gid) == group_gid {
            (s.mode >> 3) & 0o7
        } else {
            s.mode & 0o7
        };
        let need = if s.is_dir { EXECUTE } else { READ_EXECUTE };
        bits & need != need
    })
}

/// The steps from `/` to `path` (absolute), following symbolic links.
#[cfg(unix)]
pub(crate) fn steps_of(path: &std::path::Path) -> std::io::Result<Vec<Step>> {
    use std::os::unix::fs::MetadataExt;
    let mut prefixes: Vec<&std::path::Path> = path.ancestors().collect();
    prefixes.reverse();
    prefixes
        .into_iter()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| {
            let m = std::fs::metadata(p)?;
            Ok(Step {
                path: p.to_path_buf(),
                mode: m.mode(),
                gid: m.gid(),
                is_dir: m.is_dir(),
            })
        })
        .collect()
}

/// The gid of the group `name`, `None` when there is no such group.
#[cfg(unix)]
fn group_id(name: &str) -> Option<u32> {
    let name = std::ffi::CString::new(name).ok()?;
    // SAFETY: `name` is a valid C string; the result is read at once, before
    // any other call could overwrite getgrnam's static buffer.
    let entry = unsafe { libc::getgrnam(name.as_ptr()) };
    // SAFETY: a non-null result points at a valid `group`.
    (!entry.is_null()).then(|| unsafe { (*entry).gr_gid })
}

/// Refuses a binary the dynamic user cannot run, and a `--group` that does not
/// exist. The dynamic user can use only "other" permissions, plus the group's.
#[cfg(unix)]
pub(crate) fn check(binary: &std::path::Path, group: Option<&str>) -> Result<(), Failure> {
    let group_gid = match group {
        Some(g) => Some(group_id(g).ok_or_else(|| Failure(format!("--group {g}: no such group")))?),
        None => None,
    };
    let absolute = std::path::absolute(binary)?;
    // the path as given, and where it ends up after symbolic links
    let mut paths = vec![absolute.clone()];
    if let Ok(real) = std::fs::canonicalize(&absolute)
        && real != absolute
    {
        paths.push(real);
    }
    for path in paths {
        let steps = steps_of(&path)?;
        if let Some(blocked) = first_blocked(&steps, group_gid) {
            let how = match group {
                Some(g) => format!("\"other\" or the group {g}"),
                None => "\"other\"".to_string(),
            };
            return Err(Failure(format!(
                "the Service runs as a dynamic user that cannot run {}: {} (mode {:04o}) does not \
                 allow {how} to {}; install the binary in a machine-wide location such as \
                 /usr/local/bin and run `service install` from there{}",
                binary.display(),
                blocked.path.display(),
                blocked.mode & 0o7777,
                if blocked.is_dir {
                    "enter it"
                } else {
                    "read and execute it"
                },
                if group.is_none() {
                    ", or give the Service a group that can reach it with --group"
                } else {
                    ""
                },
            )));
        }
    }
    Ok(())
}

/// Not checked on a platform without Unix permissions (the systemd backend runs
/// there only under test).
#[cfg(not(unix))]
pub(crate) fn check(_binary: &std::path::Path, _group: Option<&str>) -> Result<(), Failure> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(path: &str, mode: u32, gid: u32) -> Step {
        Step {
            path: path.into(),
            mode,
            gid,
            is_dir: true,
        }
    }

    fn file(path: &str, mode: u32, gid: u32) -> Step {
        Step {
            path: path.into(),
            mode,
            gid,
            is_dir: false,
        }
    }

    #[test]
    fn a_world_readable_path_is_open() {
        let steps = [
            dir("/", 0o755, 0),
            dir("/usr", 0o755, 0),
            file("/usr/bin/x", 0o755, 0),
        ];
        assert!(first_blocked(&steps, None).is_none());
    }

    #[test]
    fn a_directory_without_other_execute_blocks_and_is_named() {
        let steps = [
            dir("/", 0o755, 0),
            dir("/home/me", 0o750, 1000),
            file("/home/me/bin/x", 0o755, 1000),
        ];
        let blocked = first_blocked(&steps, None).unwrap();
        assert_eq!(blocked.path, PathBuf::from("/home/me"));
    }

    #[test]
    fn a_binary_others_cannot_read_blocks() {
        let steps = [dir("/", 0o755, 0), file("/opt/x", 0o711, 0)];
        assert_eq!(
            first_blocked(&steps, None).unwrap().path,
            PathBuf::from("/opt/x")
        );
        let steps = [dir("/", 0o755, 0), file("/opt/x", 0o754, 0)];
        assert!(first_blocked(&steps, None).is_some(), "needs execute too");
    }

    #[test]
    fn the_group_bits_count_for_entries_of_the_group_only() {
        let steps = [
            dir("/", 0o755, 0),
            dir("/home/me", 0o750, 1000),
            file("/home/me/x", 0o750, 1000),
        ];
        assert!(first_blocked(&steps, Some(1000)).is_none());
        // another group does not help
        assert!(first_blocked(&steps, Some(1001)).is_some());
    }

    #[test]
    fn a_group_entry_is_judged_by_its_group_bits_not_other() {
        // group class applies to a member even when "other" would allow it
        let steps = [dir("/", 0o755, 0), dir("/srv", 0o705, 50)];
        assert!(first_blocked(&steps, Some(50)).is_some());
    }
}
