//! Captures the commit and target for `--version`.
//!
//! The commit is `LOCATE64_COMMIT` when set (release builds and source trees
//! without a `.git`), else `git rev-parse` of HEAD, else "unknown"; it is cut
//! to 12 characters, keeping a trailing `-dirty` (the container build wrapper
//! adds it for an uncommitted tree).
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let text = text.trim();
    (out.status.success() && !text.is_empty()).then(|| text.to_string())
}

/// Rebuild when HEAD moves: HEAD itself, the loose ref it names (through its
/// directory, which changes when git creates the ref), and packed-refs. Only
/// paths that exist are watched, and `--git-path` / `--git-common-dir` make
/// this right in worktrees.
fn watch_head(dir: &Path) {
    let watch = |p: PathBuf| {
        if p.exists() {
            println!("cargo:rerun-if-changed={}", p.display());
        }
    };
    let Some(head) = git(dir, &["rev-parse", "--git-path", "HEAD"]) else {
        return;
    };
    let head = dir.join(head);
    if let Ok(text) = std::fs::read_to_string(&head)
        && let Some(r) = text.trim().strip_prefix("ref: ")
        && let Some(path) = git(dir, &["rev-parse", "--git-path", r])
    {
        let path = dir.join(path);
        watch(path.clone());
        if let Some(parent) = path.parent() {
            watch(parent.to_path_buf());
        }
    }
    watch(head);
    if let Some(common) = git(dir, &["rev-parse", "--git-common-dir"]) {
        watch(dir.join(common).join("packed-refs"));
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=LOCATE64_COMMIT");
    let dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let given = std::env::var("LOCATE64_COMMIT")
        .ok()
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty());
    let commit = match given {
        Some(c) => c,
        None => {
            watch_head(&dir);
            git(&dir, &["rev-parse", "HEAD"]).unwrap_or_else(|| "unknown".to_string())
        }
    };
    let (sha, dirty) = match commit.strip_suffix("-dirty") {
        Some(sha) => (sha, "-dirty"),
        None => (commit.as_str(), ""),
    };
    let commit = format!("{}{dirty}", sha.chars().take(12).collect::<String>());
    let target = std::env::var("TARGET").unwrap_or_else(|_| "unknown".to_string());
    println!(
        "cargo:rustc-env=LOCATE64_LONG_VERSION={} (commit {commit}, {target})",
        std::env::var("CARGO_PKG_VERSION").unwrap()
    );
}
