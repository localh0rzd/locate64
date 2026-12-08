//! The Admin's folder browser, `GET /api/v1/admin/browse`.
use crate::support::{self, browse_url};
use locate64_server::{Seed, SeedUser, Server, ServerOptions};
use serde_json::{Value, json};
use std::path::Path;

struct Harness {
    _server: locate64_server::RunningServer,
    _state: tempfile::TempDir,
    http: reqwest::Client,
    base: String,
    admin: String,
    kid: String,
}

async fn harness() -> Harness {
    let state = tempfile::tempdir().unwrap();
    let seed = Seed {
        admin_password: Some("pw".into()),
        users: vec![SeedUser {
            name: "kid".into(),
            password: Some("kidpw".into()),
            disabled: None,
            rules: Some(vec![]),
        }],
        ..Seed::default()
    };
    let server = Server::start(ServerOptions::new(state.path().to_path_buf(), seed))
        .await
        .unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let admin = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let kid = support::api_token_for(&http, &base, "kid", "kidpw", "t").await;
    Harness {
        _server: server,
        _state: state,
        http,
        base,
        admin,
        kid,
    }
}

impl Harness {
    async fn get(&self, url: &str, token: &str) -> (u16, Value) {
        let r = self
            .http
            .get(format!("{}{url}", self.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        let s = r.status().as_u16();
        (
            s,
            serde_json::from_str(&r.text().await.unwrap()).unwrap_or(Value::Null),
        )
    }

    async fn admin(&self, url: &str) -> (u16, Value) {
        self.get(url, &self.admin).await
    }
}

fn names_in(v: &Value) -> Vec<&str> {
    v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn lists_subfolders_sorted_with_hidden_marked_and_files_left_out() {
    let h = harness().await;
    let dir = tempfile::tempdir().unwrap();
    for d in ["beta", "Alpha", ".cache", "gamma"] {
        std::fs::create_dir(dir.path().join(d)).unwrap();
    }
    std::fs::write(dir.path().join("file.txt"), b"x").unwrap();
    // Windows hides by attribute, not by a leading dot
    #[cfg(windows)]
    assert!(
        std::process::Command::new("attrib")
            .arg("+h")
            .arg(dir.path().join(".cache"))
            .status()
            .unwrap()
            .success()
    );
    let (s, v) = h.admin(&browse_url(dir.path())).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(names_in(&v), [".cache", "Alpha", "beta", "gamma"]);
    assert_eq!(v["truncated"], false);
    assert_eq!(v["path"], dir.path().to_str().unwrap());
    assert_eq!(v["parent"], dir.path().parent().unwrap().to_str().unwrap());
    let cache = &v["entries"][0];
    assert_eq!(cache["is_dir"], true);
    assert_eq!(cache["symlink"], false);
    assert_eq!(cache["hidden"], true);
    assert_eq!(v["entries"][1]["hidden"], false);
}

#[tokio::test]
async fn sorts_ignoring_ascii_case_with_bytes_breaking_ties() {
    let h = harness().await;
    let dir = tempfile::tempdir().unwrap();
    // on a case-insensitive filesystem `a` and `A` would collide
    for d in ["b", "B2", "a", "C"] {
        std::fs::create_dir(dir.path().join(d)).unwrap();
    }
    let (s, v) = h.admin(&browse_url(dir.path())).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(names_in(&v), ["a", "b", "B2", "C"]);
}

#[tokio::test]
async fn is_for_the_admin_only() {
    let h = harness().await;
    let dir = tempfile::tempdir().unwrap();
    let url = browse_url(dir.path());
    let (s, _) = h.get(&url, &h.kid).await;
    assert_eq!(s, 403);
    let r = h.http.get(format!("{}{url}", h.base)).send().await.unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn answers_not_found_not_a_directory_and_a_bad_request() {
    let h = harness().await;
    let dir = tempfile::tempdir().unwrap();
    let (s, v) = h.admin(&browse_url(&dir.path().join("nope"))).await;
    assert_eq!((s, &v["code"]), (404, &json!("not_found")), "{v}");
    let file = dir.path().join("f.txt");
    std::fs::write(&file, b"x").unwrap();
    let (s, v) = h.admin(&browse_url(&file)).await;
    assert_eq!((s, &v["code"]), (400, &json!("not_a_directory")), "{v}");
    let (s, v) = h.admin("/api/v1/admin/browse?path=relative/dir").await;
    assert_eq!((s, &v["code"]), (400, &json!("invalid_request")), "{v}");
    let (s, _) = h.admin("/api/v1/admin/browse").await;
    assert_eq!(s, 400);
}

#[tokio::test]
async fn a_file_in_the_middle_of_the_path_is_not_found() {
    let h = harness().await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f.txt");
    std::fs::write(&file, b"x").unwrap();
    let (s, v) = h.admin(&browse_url(&file.join("below"))).await;
    assert_eq!((s, &v["code"]), (404, &json!("not_found")), "{v}");
}

#[cfg(windows)]
#[tokio::test]
async fn a_path_with_characters_windows_forbids_is_not_found() {
    let h = harness().await;
    let dir = tempfile::tempdir().unwrap();
    let bad = format!("{}\\a<b", dir.path().to_str().unwrap());
    let (s, v) = h.admin(&browse_url(Path::new(&bad))).await;
    assert_eq!((s, &v["code"]), (404, &json!("not_found")), "{v}");
}

#[tokio::test]
async fn refuses_dot_and_dot_dot_segments() {
    let h = harness().await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    for tail in ["sub/..", "sub/../sub", ".", "./sub"] {
        let path = dir.path().join(tail);
        let (s, v) = h.admin(&browse_url(&path)).await;
        assert_eq!(
            (s, &v["code"]),
            (400, &json!("invalid_request")),
            "{tail}: {v}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn answers_permission_denied_for_an_unreadable_folder() {
    use std::os::unix::fs::PermissionsExt;
    let h = harness().await;
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(&locked).is_ok() {
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        eprintln!("skipped: running as a user who ignores permissions");
        return;
    }
    let (s, v) = h.admin(&browse_url(&locked)).await;
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!((s, &v["code"]), (403, &json!("permission_denied")), "{v}");
}

#[cfg(windows)]
#[tokio::test]
async fn answers_permission_denied_for_a_folder_whose_listing_is_denied() {
    struct Restore(std::path::PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = std::process::Command::new("icacls")
                .arg(&self.0)
                .args(["/remove:d", "*S-1-1-0"])
                .output();
        }
    }
    let h = harness().await;
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    let _restore = Restore(locked.clone());
    let out = std::process::Command::new("icacls")
        .arg(&locked)
        .args(["/deny", "*S-1-1-0:(RD)"])
        .output()
        .unwrap();
    assert!(out.status.success(), "icacls: {out:?}");
    if std::fs::read_dir(&locked).is_ok() {
        eprintln!("skipped: the deny entry does not stop this user listing");
        return;
    }
    let (s, v) = h.admin(&browse_url(&locked)).await;
    assert_eq!((s, &v["code"]), (403, &json!("permission_denied")), "{v}");
}

#[tokio::test]
async fn stops_at_two_thousand_entries_and_says_so() {
    let h = harness().await;
    let dir = tempfile::tempdir().unwrap();
    for i in 0..2001 {
        std::fs::create_dir(dir.path().join(format!("d{i:04}"))).unwrap();
    }
    let (s, v) = h.admin(&browse_url(dir.path())).await;
    assert_eq!(s, 200);
    assert_eq!(v["entries"].as_array().unwrap().len(), 2000);
    assert_eq!(v["truncated"], true);
    assert_eq!(names_in(&v)[0], "d0000");
    assert_eq!(names_in(&v)[1999], "d1999");
}

/// Lists `dir`, which holds `link` pointing at `target` (which holds
/// `inside`): the link is marked, a folder, and not entered.
async fn assert_link_marked_not_entered(h: &Harness, dir: &Path, link: &Path) {
    let (s, v) = h.admin(&browse_url(dir)).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(names_in(&v), ["link", "target"]);
    assert_eq!(v["entries"][0]["symlink"], true, "{v}");
    assert_eq!(v["entries"][0]["is_dir"], true);
    assert_eq!(v["entries"][1]["symlink"], false);
    // the listing of the link itself is the target's, reached on request only
    let (s, v) = h.admin(&browse_url(link)).await;
    assert_eq!(s, 200);
    assert_eq!(names_in(&v), ["inside"]);
}

fn linked_dirs() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::create_dir(target.join("inside")).unwrap();
    let link = dir.path().join("link");
    (dir, target, link)
}

#[cfg(unix)]
#[tokio::test]
async fn marks_a_symlinked_folder_and_does_not_enter_it() {
    let h = harness().await;
    let (dir, target, link) = linked_dirs();
    if let Err(e) = std::os::unix::fs::symlink(&target, &link) {
        eprintln!("skipped: cannot create a symlink here: {e}");
        return;
    }
    assert_link_marked_not_entered(&h, dir.path(), &link).await;
}

#[cfg(windows)]
#[tokio::test]
async fn marks_a_directory_junction_and_does_not_enter_it() {
    let h = harness().await;
    let (dir, target, link) = linked_dirs();
    let out = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(&target)
        .output()
        .unwrap();
    assert!(out.status.success(), "mklink /J: {out:?}");
    assert_link_marked_not_entered(&h, dir.path(), &link).await;
}

#[cfg(windows)]
#[tokio::test]
async fn marks_a_symlinked_folder_and_does_not_enter_it() {
    let h = harness().await;
    let (dir, target, link) = linked_dirs();
    if let Err(e) = std::os::windows::fs::symlink_dir(&target, &link) {
        eprintln!("skipped: cannot create a symlink here: {e}");
        return;
    }
    assert_link_marked_not_entered(&h, dir.path(), &link).await;
}

#[cfg(windows)]
#[tokio::test]
async fn takes_drive_and_unc_paths_and_has_no_parent_at_a_root() {
    let h = harness().await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let plain = dir.path().to_str().unwrap().replace('/', "\\");
    let (s, v) = h.admin(&browse_url(Path::new(&plain))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(names_in(&v), ["sub"]);
    let drive: String = plain.chars().take(3).collect(); // `C:\`
    let (s, v) = h.admin(&browse_url(Path::new(&drive))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["parent"], Value::Null);
    let fwd = plain.replace('\\', "/");
    let (s, _) = h.admin(&browse_url(Path::new(&fwd))).await;
    assert_eq!(s, 200);
    // `\\localhost\C$\...`, when this machine lets anyone list it
    let unc = format!(r"\\localhost\{}${}", &plain[..1], &plain[2..]);
    if std::fs::read_dir(&unc).is_err() {
        eprintln!("skipped UNC listing: the administrative share cannot be listed here");
        return;
    }
    let (s, v) = h.admin(&browse_url(Path::new(&unc))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(names_in(&v), ["sub"]);
    let share_root = format!(r"\\localhost\{}$\", &plain[..1]);
    let (s, v) = h.admin(&browse_url(Path::new(&share_root))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["parent"], Value::Null);
}
