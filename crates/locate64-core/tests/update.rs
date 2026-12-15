#![cfg(feature = "native")]
//! Real temp directory -> Update -> Index -> Query.
use locate64_core::{Config, EntryKind, Hit, Index, Query, UpdateError, UpdateReport, update};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

struct Setup {
    tree: TempDir,
    data: TempDir,
}

fn setup() -> Setup {
    Setup {
        tree: TempDir::new().unwrap(),
        data: TempDir::new().unwrap(),
    }
}

/// A path as TOML text: forward slashes, so one kind of separator and no escapes.
fn fwd(p: &Path) -> String {
    p.display()
        .to_string()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

fn toml_for(scan: &Path, published: Option<&str>, exclude: &[&str], one_fs: bool) -> String {
    let published = published
        .map(|p| format!("published_path = '{p}'\n"))
        .unwrap_or_default();
    let exclude = exclude
        .iter()
        .map(|e| format!("'{e}'"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "[databases.test]\none_filesystem = {one_fs}\n[[databases.test.roots]]\nscan_path = '{}'\n{published}exclude = [{exclude}]\n",
        fwd(scan)
    )
}

fn run_update(s: &Setup, toml: &str) -> Result<UpdateReport, UpdateError> {
    let config = Config::parse(toml).unwrap();
    update(config.database("test").unwrap(), s.data.path())
}

fn update_tree(s: &Setup) -> (UpdateReport, Index) {
    let report = run_update(s, &toml_for(s.tree.path(), None, &[], true)).unwrap();
    let index = Index::open(report.index_path()).unwrap();
    (report, index)
}

fn search(index: &Index, q: &str) -> Vec<Hit> {
    index.search(&Query::parse(q).unwrap())
}

fn rel(hits: &[Hit], root: &Path) -> Vec<String> {
    let root = locate64_core::canonical_published_path(root.to_str().unwrap());
    hits.iter()
        .map(|h| h.published_path().strip_prefix(&root).unwrap().to_string())
        .collect()
}

#[test]
fn files_and_dirs_are_searchable_with_size_mtime_and_type() {
    let s = setup();
    fs::create_dir(s.tree.path().join("sub")).unwrap();
    fs::write(s.tree.path().join("sub/hello.txt"), b"12345").unwrap();
    let expected_mtime = fs::metadata(s.tree.path().join("sub/hello.txt"))
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;

    let (report, index) = update_tree(&s);
    assert_eq!(report.entries(), 3); // root, sub, hello.txt
    assert_eq!(report.index_version(), index.version());
    assert_eq!(report.errors().count(), 0);

    let hits = search(&index, "hello");
    assert_eq!(rel(&hits, s.tree.path()), ["/sub/hello.txt"]);
    assert_eq!(hits[0].kind(), EntryKind::File);
    assert_eq!(hits[0].size(), Some(5));
    assert_eq!(hits[0].mtime(), expected_mtime);
    assert!(!hits[0].flags().hidden && !hits[0].flags().symlink);

    let dirs = search(&index, "type:dir sub");
    assert_eq!(rel(&dirs, s.tree.path()), ["/sub"]);
}

#[test]
fn hidden_and_readonly_files_carry_flags() {
    let s = setup();
    fs::write(s.tree.path().join(".secret"), b"x").unwrap();
    let ro = s.tree.path().join("locked.txt");
    fs::write(&ro, b"x").unwrap();
    let mut perms = fs::metadata(&ro).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&ro, perms).unwrap();
    fs::write(s.tree.path().join("plain.txt"), b"x").unwrap();

    let (_, index) = update_tree(&s);
    let flags = |q: &str| search(&index, q)[0].flags();
    #[cfg(unix)]
    assert!(flags(".secret").hidden);
    assert!(flags("locked").readonly);
    assert!(!flags("locked").hidden);
    assert!(!flags("plain").readonly && !flags("plain").hidden && !flags("plain").system);
}

#[cfg(unix)]
#[test]
fn symlinks_are_recorded_and_never_followed_even_in_a_loop() {
    use std::os::unix::fs::symlink;
    let s = setup();
    let t = s.tree.path();
    fs::create_dir(t.join("real")).unwrap();
    fs::write(t.join("real/inside.txt"), b"abc").unwrap();
    symlink(t.join("real"), t.join("alias")).unwrap(); // dir symlink
    symlink(t.join("real/inside.txt"), t.join("file-link")).unwrap();
    symlink(t, t.join("real/loop")).unwrap(); // points at an ancestor
    symlink(t.join("nowhere"), t.join("dangling")).unwrap();

    let (report, index) = update_tree(&s);
    assert_eq!(report.errors().count(), 0);
    let links = search(&index, "type:link");
    assert_eq!(
        rel(&links, t),
        ["/alias", "/dangling", "/file-link", "/real/loop"]
    );
    assert!(links.iter().all(|h| h.flags().symlink));
    // Nothing was found through a link: inside.txt exists exactly once.
    assert_eq!(rel(&search(&index, "inside"), t), ["/real/inside.txt"]);
    // 1 root + real + inside.txt + 4 links
    assert_eq!(index.len(), 7);
}

#[test]
fn exclusion_globs_remove_matching_subtrees() {
    let s = setup();
    let t = s.tree.path();
    fs::create_dir_all(t.join("app/node_modules/dep")).unwrap();
    fs::write(t.join("app/node_modules/dep/index.js"), b"x").unwrap();
    fs::write(t.join("app/main.js"), b"x").unwrap();
    fs::create_dir_all(t.join("node_modules")).unwrap();
    fs::write(t.join("node_modules/top.js"), b"x").unwrap();
    fs::write(t.join("notes.log"), b"x").unwrap();
    fs::write(t.join("app/keep.log"), b"x").unwrap();

    let toml = toml_for(t, None, &["**/node_modules", "/*.log"], true);
    let report = run_update(&s, &toml).unwrap();
    let index = Index::open(report.index_path()).unwrap();
    let all = index.entries();
    let got: Vec<String> = all
        .iter()
        .map(|e| {
            e.published_path
                .strip_prefix(&locate64_core::canonical_published_path(
                    t.to_str().unwrap(),
                ))
                .unwrap()
                .to_string()
        })
        .collect();
    // `/*.log` is anchored to the Root and does not cross `/`, so app/keep.log stays.
    assert_eq!(got, ["", "/app", "/app/keep.log", "/app/main.js"]);
}

/// Paths of all Entries under the tree, Root-relative, sorted.
fn excluded_tree(s: &Setup, exclude: &[&str]) -> Vec<String> {
    let t = s.tree.path();
    let report = run_update(s, &toml_for(t, None, exclude, true)).unwrap();
    let index = Index::open(report.index_path()).unwrap();
    let mut got = rel(&search(&index, ""), t);
    got.sort();
    got
}

#[test]
fn a_bare_name_excludes_at_any_depth_with_its_contents() {
    let s = setup();
    let t = s.tree.path();
    fs::create_dir_all(t.join("a/b/node_modules/dep")).unwrap();
    fs::write(t.join("a/b/node_modules/dep/x.js"), b"x").unwrap();
    fs::write(t.join("a/b/keep.js"), b"x").unwrap();
    assert_eq!(
        excluded_tree(&s, &["node_modules"]),
        ["", "/a", "/a/b", "/a/b/keep.js"]
    );
}

#[test]
fn a_leading_slash_anchors_to_the_root() {
    let s = setup();
    let t = s.tree.path();
    fs::create_dir_all(t.join("build")).unwrap();
    fs::create_dir_all(t.join("src/build")).unwrap();
    assert_eq!(excluded_tree(&s, &["/build"]), ["", "/src", "/src/build"]);
}

#[test]
fn a_trailing_slash_matches_directories_only() {
    let s = setup();
    let t = s.tree.path();
    fs::create_dir_all(t.join("a/target")).unwrap();
    fs::write(t.join("target"), b"x").unwrap();
    assert_eq!(excluded_tree(&s, &["target/"]), ["", "/a", "/target"]);
}

#[test]
fn an_excluded_directory_adds_nothing_to_its_parents_folder_size() {
    let s = setup();
    let t = s.tree.path();
    fs::create_dir_all(t.join("p/skip")).unwrap();
    fs::write(t.join("p/skip/big"), vec![0u8; 1000]).unwrap();
    fs::write(t.join("p/small"), b"12345").unwrap();
    let report = run_update(&s, &toml_for(t, None, &["skip/"], true)).unwrap();
    let index = Index::open(report.index_path()).unwrap();
    let p = search(&index, "type:dir p")
        .into_iter()
        .find(|h| h.published_path().ends_with("/p"))
        .unwrap();
    assert_eq!((p.folder_size(), p.entry_count()), (Some(5), Some(1)));
    assert!(search(&index, "skip").is_empty());
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn patterns_ignore_case_on_windows_and_macos() {
    let s = setup();
    fs::create_dir_all(s.tree.path().join("a/.GIT")).unwrap();
    assert_eq!(excluded_tree(&s, &[".git"]), ["", "/a"]);
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn patterns_respect_case_on_linux() {
    let s = setup();
    fs::create_dir_all(s.tree.path().join("Build")).unwrap();
    fs::create_dir_all(s.tree.path().join("build")).unwrap();
    assert_eq!(excluded_tree(&s, &["build"]), ["", "/Build"]);
}

#[test]
fn hits_show_the_published_path_when_it_differs_from_the_scan_path() {
    let s = setup();
    fs::create_dir(s.tree.path().join("a")).unwrap();
    fs::write(s.tree.path().join("a/song.flac"), b"x").unwrap();
    let toml = toml_for(s.tree.path(), Some("/mnt/tank/media/"), &[], true);
    let report = run_update(&s, &toml).unwrap();
    let index = Index::open(report.index_path()).unwrap();
    let paths: Vec<String> = search(&index, "")
        .iter()
        .map(|h| h.published_path().to_string())
        .collect();
    assert_eq!(
        paths,
        [
            "/mnt/tank/media",
            "/mnt/tank/media/a",
            "/mnt/tank/media/a/song.flac"
        ]
    );
}

#[cfg(unix)]
#[test]
fn an_unreadable_subdirectory_is_counted_while_the_update_succeeds() {
    use std::os::unix::fs::PermissionsExt;
    let s = setup();
    let t = s.tree.path();
    fs::create_dir(t.join("locked")).unwrap();
    fs::write(t.join("locked/hidden-from-us.txt"), b"x").unwrap();
    fs::write(t.join("ok.txt"), b"x").unwrap();
    fs::set_permissions(t.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
    let can_still_read = fs::read_dir(t.join("locked")).is_ok(); // e.g. running as root

    let result = run_update(&s, &toml_for(t, None, &[], true));
    fs::set_permissions(t.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    let report = result.unwrap();
    if can_still_read {
        eprintln!("skipped: permissions are not enforced for this user");
        return;
    }
    assert_eq!(report.errors().count(), 1);
    assert!(report.errors().paths()[0].path.ends_with("locked"));
    let index = Index::open(report.index_path()).unwrap();
    assert_eq!(rel(&search(&index, "locked"), t), ["/locked"]);
    assert_eq!(rel(&search(&index, "ok.txt"), t), ["/ok.txt"]);
}

#[test]
fn a_missing_root_fails_the_update() {
    let s = setup();
    let gone = s.tree.path().join("gone");
    let err = run_update(&s, &toml_for(&gone, None, &[], true)).unwrap_err();
    assert!(err.to_string().contains("gone"), "{err}");
}

#[test]
fn btime_is_present_exactly_where_the_os_provides_it() {
    let s = setup();
    fs::write(s.tree.path().join("f.txt"), b"x").unwrap();
    let expected = fs::metadata(s.tree.path().join("f.txt"))
        .unwrap()
        .created()
        .ok()
        .map(|t| t.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64);
    let (_, index) = update_tree(&s);
    assert_eq!(search(&index, "f.txt")[0].btime(), expected);
}

#[cfg(target_os = "linux")]
#[test]
fn a_root_does_not_cross_into_another_filesystem_by_default() {
    use std::os::unix::fs::MetadataExt;
    // `/proc` is its own filesystem under `/`. Scan `/` with every sibling
    // of `proc` (and the numeric process dirs) excluded.
    let (Ok(root), Ok(proc_)) = (fs::metadata("/"), fs::metadata("/proc")) else {
        return;
    };
    if root.dev() == proc_.dev() {
        eprintln!("skipped: /proc shares a filesystem with /");
        return;
    }
    // Names that are not UTF-8 are skipped (cannot be indexed anyway) and glob
    // metacharacters are escaped.
    let escape = |n: &str| {
        n.chars()
            .flat_map(|c| {
                let esc = "*?[]{}\\".contains(c).then_some('\\');
                esc.into_iter().chain(std::iter::once(c))
            })
            .collect::<String>()
    };
    let mut exclude: Vec<String> = fs::read_dir("/")
        .unwrap()
        .filter_map(|e| e.unwrap().file_name().into_string().ok())
        .filter(|n| n != "proc")
        .map(|n| format!("/{}", escape(&n)))
        .collect();
    exclude.push("proc/[0-9]*".into());
    let exclude: Vec<&str> = exclude.iter().map(String::as_str).collect();

    let s = setup();
    let scan = |one_fs| {
        let toml = toml_for(Path::new("/"), None, &exclude, one_fs);
        let report = run_update(&s, &toml).unwrap();
        Index::open(report.index_path()).unwrap().entries()
    };
    let confined: Vec<String> = scan(true).into_iter().map(|e| e.published_path).collect();
    assert_eq!(confined, ["/", "/proc"]);
    let crossing = scan(false);
    assert!(
        crossing
            .iter()
            .any(|e| e.published_path.starts_with("/proc/"))
    );
}

#[cfg(unix)]
#[test]
fn a_name_that_is_not_utf8_is_reported_and_skipped_with_its_subtree() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let s = setup();
    let t = s.tree.path();
    let bad = t.join(OsStr::from_bytes(b"bad-\xff-name"));
    if fs::create_dir(&bad).is_err() {
        eprintln!("skipped: filesystem rejects non-UTF-8 names");
        return;
    }
    fs::write(bad.join("inside.txt"), b"x").unwrap();
    fs::write(t.join("good.txt"), b"x").unwrap();
    let (report, index) = update_tree(&s);
    assert_eq!(report.errors().count(), 1);
    assert!(report.errors().paths()[0].message.contains("UTF-8"));
    assert_eq!(rel(&search(&index, ""), t), ["", "/good.txt"]);
}

#[test]
fn a_very_deep_tree_is_scanned() {
    let s = setup();
    let mut p = s.tree.path().to_path_buf();
    for _ in 0..1000 {
        p.push("d");
    }
    if fs::create_dir_all(&p).is_err() {
        eprintln!("skipped: path too long for this platform");
        return;
    }
    fs::write(p.join("bottom.txt"), b"x").unwrap();
    let (report, index) = update_tree(&s);
    assert_eq!(report.errors().count(), 0);
    assert_eq!(index.len(), 1002);
    assert_eq!(search(&index, "bottom").len(), 1);
}

/// Roots as (scan path, published path, exclusions).
fn toml_roots(roots: &[(&Path, &str, &[&str])]) -> String {
    let mut out = String::from("[databases.test]\n");
    for (scan, published, ex) in roots {
        let ex = ex
            .iter()
            .map(|e| format!("'{e}'"))
            .collect::<Vec<_>>()
            .join(", ");
        out += &format!(
            "[[databases.test.roots]]\nscan_path = '{}'\npublished_path = '{published}'\nexclude = [{ex}]\n",
            fwd(scan)
        );
    }
    out
}

fn entries_of(report: &UpdateReport) -> Vec<(String, EntryKind)> {
    Index::open(report.index_path())
        .unwrap()
        .entries()
        .into_iter()
        .map(|e| (e.published_path, e.kind))
        .collect()
}

#[cfg(unix)]
#[test]
fn a_nested_root_shadows_a_symlink_of_the_covering_root() {
    use std::os::unix::fs::symlink;
    let s = setup();
    let (t, other) = (s.tree.path(), TempDir::new().unwrap());
    fs::create_dir(t.join("r")).unwrap();
    fs::create_dir(other.path().join("real")).unwrap();
    fs::write(other.path().join("real/x.txt"), b"x").unwrap();
    symlink(other.path().join("real"), t.join("r/a")).unwrap();
    let toml = toml_roots(&[
        (&t.join("r"), "/P/r", &[]),
        (&other.path().join("real"), "/P/r/a", &[]),
    ]);
    let report = run_update(&s, &toml).unwrap();
    use EntryKind::*;
    assert_eq!(
        entries_of(&report),
        [
            ("/P/r".to_string(), Dir),
            ("/P/r/a".to_string(), Dir),
            ("/P/r/a/x.txt".to_string(), File)
        ]
    );
}

#[test]
fn a_nested_root_shadows_a_file_of_the_covering_root() {
    let s = setup();
    let (t, other) = (s.tree.path(), TempDir::new().unwrap());
    fs::write(t.join("f"), b"x").unwrap();
    fs::write(other.path().join("x.txt"), b"x").unwrap();
    let toml = toml_roots(&[(t, "/P", &[]), (other.path(), "/P/f", &[])]);
    let report = run_update(&s, &toml).unwrap();
    use EntryKind::*;
    assert_eq!(
        entries_of(&report),
        [
            ("/P".to_string(), Dir),
            ("/P/f".to_string(), Dir),
            ("/P/f/x.txt".to_string(), File)
        ]
    );
}

#[test]
fn gap_directories_are_synthetic_and_never_dropped_when_layouts_differ() {
    let s = setup();
    let (t, other) = (s.tree.path(), TempDir::new().unwrap());
    // Scan layout (shallow) differs from the Published layout (deep).
    fs::write(other.path().join("w.txt"), b"x").unwrap();
    let toml = toml_roots(&[(t, "/P", &[]), (other.path(), "/P/g/h/w", &[])]);
    let report = run_update(&s, &toml).unwrap();
    assert_eq!(report.errors().count(), 0);
    let index = Index::open(report.index_path()).unwrap();
    let all = index.entries();
    let get = |p: &str| all.iter().find(|e| e.published_path == p).unwrap();
    for gap in ["/P/g", "/P/g/h"] {
        let e = get(gap);
        assert_eq!(e.kind, EntryKind::Dir);
        assert_eq!((e.mtime, e.btime), (0, None));
        assert_eq!(e.flags, Default::default());
    }
    get("/P/g/h/w/w.txt");
}

#[test]
fn a_short_gap_takes_no_metadata_from_the_nested_scan_path() {
    let s = setup();
    let t = s.tree.path();
    let other = TempDir::new().unwrap();
    let w = other.path().join("w");
    fs::create_dir(&w).unwrap();
    let toml = toml_roots(&[(t, "/P", &[]), (&w, "/P/g/w", &[])]);
    let report = run_update(&s, &toml).unwrap();
    let index = Index::open(report.index_path()).unwrap();
    let all = index.entries();
    let g = all.iter().find(|e| e.published_path == "/P/g").unwrap();
    // `other` (B's scan parent) has a real mtime; the gap must not use it.
    assert_ne!(
        fs::metadata(other.path()).unwrap().modified().unwrap(),
        std::time::UNIX_EPOCH
    );
    assert_eq!((g.mtime, g.btime), (0, None));
}

#[test]
fn a_file_ancestor_of_a_gap_is_shadowed_by_synthetic_directories() {
    let s = setup();
    let (t, other) = (s.tree.path(), TempDir::new().unwrap());
    fs::write(t.join("f"), b"x").unwrap();
    fs::write(other.path().join("w.txt"), b"x").unwrap();
    let toml = toml_roots(&[(t, "/P", &[]), (other.path(), "/P/f/g/w", &[])]);
    let report = run_update(&s, &toml).unwrap();
    let all = Index::open(report.index_path()).unwrap().entries();
    for p in ["/P/f", "/P/f/g"] {
        let e = all.iter().find(|e| e.published_path == p).unwrap();
        assert_eq!((e.kind, e.mtime), (EntryKind::Dir, 0), "{p}");
    }
    assert!(all.iter().any(|e| e.published_path == "/P/f/g/w/w.txt"));
}

#[test]
fn roots_listed_deepest_first_keep_real_metadata_for_the_middle_root() {
    let s = setup();
    let t = s.tree.path();
    let (a, c) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let toml = toml_roots(&[
        (c.path(), "/P/a/b/c", &[]),
        (t, "/P", &[]),
        (a.path(), "/P/a", &[]),
    ]);
    let report = run_update(&s, &toml).unwrap();
    let all = Index::open(report.index_path()).unwrap().entries();
    let get = |p: &str| all.iter().find(|e| e.published_path == p).unwrap();
    assert_ne!(get("/P/a").mtime, 0);
    assert_eq!(get("/P/a/b").mtime, 0); // the only synthetic gap
    get("/P/a/b/c");
}

#[test]
fn nfd_and_nfc_spellings_of_a_shadowed_file_still_build() {
    let s = setup();
    let (t, other) = (s.tree.path(), TempDir::new().unwrap());
    fs::write(t.join("caf\u{e9}"), b"x").unwrap(); // NFC file
    fs::write(other.path().join("w.txt"), b"x").unwrap();
    let toml = toml_roots(&[(t, "/P", &[]), (other.path(), "/P/cafe\u{301}/w", &[])]);
    let report = run_update(&s, &toml).unwrap();
    let all = Index::open(report.index_path()).unwrap().entries();
    let e = all
        .iter()
        .find(|e| e.published_path == "/P/caf\u{e9}")
        .unwrap();
    assert_eq!(e.kind, EntryKind::Dir);
    assert!(
        all.iter()
            .any(|e| e.published_path == "/P/caf\u{e9}/w/w.txt")
    );
}

fn entries_after_update(toml_head: &str, root_extra: &str, s: &Setup) -> Vec<String> {
    let t = s.tree.path();
    fs::create_dir_all(t.join("a/node_modules")).unwrap();
    fs::write(t.join("a/node_modules/x.js"), b"x").unwrap();
    fs::write(t.join("a/keep.log"), b"x").unwrap();
    fs::write(t.join("a/own.tmp"), b"x").unwrap();
    let toml = format!(
        "{toml_head}[databases.test]\n[[databases.test.roots]]\nscan_path = '{}'\n{root_extra}",
        fwd(t)
    );
    let report = run_update(s, &toml).unwrap();
    let index = Index::open(report.index_path()).unwrap();
    let mut got = rel(&search(&index, ""), t);
    got.sort();
    got
}

#[test]
fn the_global_list_and_a_roots_own_list_both_apply() {
    let s = setup();
    assert_eq!(
        entries_after_update("exclude = ['node_modules/']\n", "exclude = ['*.tmp']\n", &s),
        ["", "/a", "/a/keep.log"]
    );
}

#[test]
fn global_exclude_false_keeps_only_the_roots_own_patterns() {
    let s = setup();
    assert_eq!(
        entries_after_update(
            "exclude = ['node_modules/']\n",
            "global_exclude = false\nexclude = ['*.tmp']\n",
            &s
        ),
        [
            "",
            "/a",
            "/a/keep.log",
            "/a/node_modules",
            "/a/node_modules/x.js"
        ]
    );
}

#[test]
fn the_global_list_applies_to_every_root_of_every_database() {
    let s = setup();
    let other = TempDir::new().unwrap();
    for t in [s.tree.path(), other.path()] {
        fs::create_dir_all(t.join("node_modules")).unwrap();
        fs::write(t.join("keep"), b"x").unwrap();
    }
    let toml = format!(
        "exclude = ['node_modules/']\n\
         [databases.test]\n[[databases.test.roots]]\nscan_path = '{}'\n\
         [databases.second]\n[[databases.second.roots]]\nscan_path = '{}'\n",
        fwd(s.tree.path()),
        fwd(other.path())
    );
    let config = Config::parse(&toml).unwrap();
    for (name, t) in [("test", s.tree.path()), ("second", other.path())] {
        let report = update(config.database(name).unwrap(), s.data.path()).unwrap();
        let index = Index::open(report.index_path()).unwrap();
        let mut got = rel(&search(&index, ""), t);
        got.sort();
        assert_eq!(got, ["", "/keep"], "{name}");
    }
}

#[test]
fn report_counts_excluded_directories_but_not_their_contents_or_files() {
    let s = setup();
    let t = s.tree.path();
    fs::create_dir_all(t.join("a/node_modules/deep/node_modules")).unwrap();
    fs::create_dir_all(t.join("node_modules/x")).unwrap();
    fs::create_dir(t.join("keep")).unwrap();
    fs::write(t.join("keep/skip.log"), b"x").unwrap();
    let report = run_update(&s, &toml_for(t, None, &["node_modules", "*.log"], true)).unwrap();
    assert_eq!(report.excluded_dirs(), 2);
}

#[test]
fn report_counts_no_excluded_directories_without_exclusions() {
    let s = setup();
    fs::create_dir(s.tree.path().join("sub")).unwrap();
    let (report, _) = update_tree(&s);
    assert_eq!(report.excluded_dirs(), 0);
}

#[test]
fn report_sums_excluded_directories_over_roots() {
    let s = setup();
    let (a, b) = (s.tree.path().join("a"), s.tree.path().join("b"));
    fs::create_dir_all(a.join("skipme")).unwrap();
    fs::create_dir_all(b.join("sub/skipme")).unwrap();
    fs::create_dir_all(b.join("skipme2")).unwrap();
    let toml = format!(
        "[databases.test]\n[[databases.test.roots]]\nscan_path = '{}'\nexclude = ['skipme']\n[[databases.test.roots]]\nscan_path = '{}'\nexclude = ['skipme', 'skipme2']\n",
        fwd(&a),
        fwd(&b)
    );
    assert_eq!(run_update(&s, &toml).unwrap().excluded_dirs(), 3);
}

mod runtime_files {
    use super::{fs, toml_for};
    use locate64_core::{
        Config, UpdateError, UpdateOptions, UpdatePhase, UpdateTrigger, lock_path, request_stop,
        running_updates, update_published, wait_until_idle,
    };
    use std::sync::mpsc;
    use std::time::Duration;
    use tempfile::TempDir;

    struct Dirs {
        tree: TempDir,
        data: TempDir,
        runtime: TempDir,
    }

    fn dirs() -> Dirs {
        let d = Dirs {
            tree: TempDir::new().unwrap(),
            data: TempDir::new().unwrap(),
            runtime: TempDir::new().unwrap(),
        };
        fs::create_dir(d.tree.path().join("sub")).unwrap();
        fs::write(d.tree.path().join("sub/a.txt"), b"abc").unwrap();
        d
    }

    fn config(d: &Dirs) -> Config {
        Config::parse(&toml_for(d.tree.path(), None, &[], true)).unwrap()
    }

    fn progress_file(d: &Dirs) -> std::path::PathBuf {
        d.runtime.path().join("test.progress")
    }

    #[test]
    fn progress_file_is_written_during_an_update_and_gone_afterwards() {
        let d = dirs();
        let config = config(&d);
        // a first Update, so the next one has a previous Entry count
        update_published(
            config.database("test").unwrap(),
            d.data.path(),
            d.runtime.path(),
            UpdateTrigger::Timer,
            &UpdateOptions::default(),
        )
        .unwrap();
        assert!(!progress_file(&d).exists());

        let seen = std::sync::Mutex::new(None);
        let observe = |_: &locate64_core::UpdateProgress| {
            let mut seen = seen.lock().unwrap();
            if seen.is_none() {
                *seen = Some(running_updates(d.runtime.path(), d.data.path()));
            }
        };
        let options = UpdateOptions::default().progress(&observe);
        update_published(
            config.database("test").unwrap(),
            d.data.path(),
            d.runtime.path(),
            UpdateTrigger::Gui,
            &options,
        )
        .unwrap();

        let during = seen.into_inner().unwrap().expect("observer ran");
        assert_eq!(during.len(), 1);
        let u = &during[0];
        assert_eq!(u.database, "test");
        assert_eq!(u.pid, std::process::id());
        assert_eq!(u.trigger, UpdateTrigger::Gui);
        assert!(u.started_by_hand());
        // root + sub + a.txt
        assert_eq!(u.previous_entries, Some(3));
        assert_eq!(u.progress.phase, UpdatePhase::Scanning);
        assert!(!progress_file(&d).exists());
    }

    /// A scan that goes quiet inside the scanning phase (its snapshots come
    /// early, then the work continues for seconds) must still show its last
    /// counts in the progress file, at least once per poll.
    #[test]
    fn the_progress_file_shows_scanning_counts_while_the_scan_is_quiet() {
        let d = dirs();
        let config = config(&d);
        let calls = std::sync::atomic::AtomicU64::new(0);
        let (tx, rx) = mpsc::channel::<()>();
        let tx = std::sync::Mutex::new(tx);
        // holds the scan; dropping the sender (a failed assertion) frees it
        let (release, held) = mpsc::channel::<()>();
        let held = std::sync::Mutex::new(held);
        // a clock that moves a second per reading, so every tick passes the throttle
        let n = std::sync::atomic::AtomicU64::new(0);
        let clock =
            move || Duration::from_secs(n.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let quiet = |p: &locate64_core::UpdateProgress| {
            // the second snapshot has counts; the scan then stalls
            if calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 1 {
                assert!(p.folders > 0);
                tx.lock().unwrap().send(()).unwrap();
                let _ = held.lock().unwrap().recv();
            }
        };
        let options = UpdateOptions::default()
            .progress(&quiet)
            .clock(&clock)
            .poll_interval(Duration::from_millis(10));
        std::thread::scope(|s| {
            let release = release;
            s.spawn(|| {
                update_published(
                    config.database("test").unwrap(),
                    d.data.path(),
                    d.runtime.path(),
                    UpdateTrigger::Gui,
                    &options,
                )
                .unwrap();
            });
            rx.recv_timeout(Duration::from_secs(10))
                .expect("a quiet snapshot");
            let mut shown = 0;
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
                if let Some(u) = running_updates(d.runtime.path(), d.data.path()).first() {
                    assert_eq!(u.progress.phase, UpdatePhase::Scanning);
                    shown = u.progress.files + u.progress.folders;
                    if shown > 0 {
                        break;
                    }
                }
            }
            assert!(
                shown > 0,
                "the file kept the zero counts of the first snapshot"
            );
            drop(release);
        });
    }

    /// A quiet stretch writes the file once for the snapshot it missed, then
    /// leaves it alone (on a slow disk, rewriting it every second is a cost).
    #[test]
    fn a_quiet_scan_does_not_rewrite_an_unchanged_progress_file() {
        let d = dirs();
        let config = config(&d);
        let calls = std::sync::atomic::AtomicU64::new(0);
        let n = std::sync::atomic::AtomicU64::new(0);
        let clock =
            move || Duration::from_secs(n.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let (tx, rx) = mpsc::channel::<()>();
        let tx = std::sync::Mutex::new(tx);
        // holds the scan; dropping the sender (a failed assertion) frees it
        let (release, held) = mpsc::channel::<()>();
        let held = std::sync::Mutex::new(held);
        let polls = std::sync::atomic::AtomicU64::new(0);
        let polled = || {
            polls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        };
        let quiet = |_: &locate64_core::UpdateProgress| {
            if calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 1 {
                tx.lock().unwrap().send(()).unwrap();
                let _ = held.lock().unwrap().recv();
            }
        };
        let options = UpdateOptions::default()
            .progress(&quiet)
            .clock(&clock)
            .poll_interval(Duration::from_millis(5))
            .polled(&polled);
        let stamp = || {
            fs::metadata(progress_file(&d))
                .and_then(|m| m.modified())
                .ok()
        };
        std::thread::scope(|s| {
            s.spawn(|| {
                update_published(
                    config.database("test").unwrap(),
                    d.data.path(),
                    d.runtime.path(),
                    UpdateTrigger::Gui,
                    &options,
                )
                .unwrap();
            });
            let release = release;
            rx.recv_timeout(Duration::from_secs(10))
                .expect("a quiet snapshot");
            let at = |n: u64| {
                crate::common::until("the poller keeps polling", || {
                    polls.load(std::sync::atomic::Ordering::SeqCst) >= n
                })
            };
            // let the poller publish what the throttle kept back, then watch
            // several more polls go by
            at(3);
            let first = stamp().expect("the file exists");
            let seen = polls.load(std::sync::atomic::Ordering::SeqCst);
            at(seen + 5);
            assert_eq!(stamp(), Some(first), "rewritten with nothing new");
            drop(release);
        });
    }

    #[test]
    fn the_progress_file_follows_every_phase_change() {
        let d = dirs();
        let config = config(&d);
        let in_file = std::sync::Mutex::new(Vec::new());
        let observe = |p: &locate64_core::UpdateProgress| {
            // runs right after the file write for this snapshot
            let text = fs::read_to_string(progress_file(&d)).unwrap_or_default();
            let phase = ["scanning", "building", "writing"]
                .into_iter()
                .find(|n| text.contains(&format!("\"phase\":\"{n}\"")));
            in_file.lock().unwrap().push((p.phase, phase));
        };
        update_published(
            config.database("test").unwrap(),
            d.data.path(),
            d.runtime.path(),
            UpdateTrigger::Hand,
            &UpdateOptions::default().progress(&observe),
        )
        .unwrap();
        let seen = in_file.into_inner().unwrap();
        for (want, name) in [
            (UpdatePhase::Building, "building"),
            (UpdatePhase::Writing, "writing"),
        ] {
            let hit = seen
                .iter()
                .find(|(p, _)| *p == want)
                .expect("phase emitted");
            assert_eq!(hit.1, Some(name), "{seen:?}");
        }
    }

    #[test]
    fn stop_with_an_invalid_name_is_invalid_input() {
        let d = dirs();
        let e = request_stop(d.runtime.path(), d.data.path(), "../x").unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_stop_file_cancels_the_update_within_a_poll_and_is_removed() {
        let d = dirs();
        let config = config(&d);
        let (tx, rx) = mpsc::channel();
        let first = std::sync::atomic::AtomicBool::new(true);
        // Holds the first snapshot until the stop file has been polled.
        let (release, held) = mpsc::channel::<()>();
        let held = std::sync::Mutex::new(held);
        let hold = |_: &locate64_core::UpdateProgress| {
            if first.swap(false, std::sync::atomic::Ordering::SeqCst) {
                tx.send(()).unwrap();
                let _ = held.lock().unwrap().recv();
            }
        };
        let options = UpdateOptions::default()
            .progress(&hold)
            .poll_interval(Duration::from_millis(10));
        let result = std::thread::scope(|s| {
            let run = s.spawn(|| {
                update_published(
                    config.database("test").unwrap(),
                    d.data.path(),
                    d.runtime.path(),
                    UpdateTrigger::Hand,
                    &options,
                )
            });
            rx.recv_timeout(Duration::from_secs(10)).unwrap();
            let release = release;
            assert!(request_stop(d.runtime.path(), d.data.path(), "test").unwrap());
            // the poller takes the request: the Update now knows it is stopped
            let stop = d.runtime.path().join("test.stop");
            crate::common::until("the stop file is polled", || !stop.exists());
            drop(release);
            run.join().unwrap()
        });
        assert!(matches!(result, Err(UpdateError::Cancelled)), "{result:?}");
        assert!(!d.runtime.path().join("test.stop").exists());
        assert!(!progress_file(&d).exists());
    }

    #[test]
    fn a_stale_stop_file_does_not_cancel_a_new_update() {
        let d = dirs();
        fs::write(d.runtime.path().join("test.stop"), b"").unwrap();
        let config = config(&d);
        update_published(
            config.database("test").unwrap(),
            d.data.path(),
            d.runtime.path(),
            UpdateTrigger::Hand,
            &UpdateOptions::default(),
        )
        .unwrap();
        assert!(!d.runtime.path().join("test.stop").exists());
    }

    fn hold_lock(d: &Dirs) -> fs::File {
        let lock = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(lock_path(d.data.path(), "test"))
            .unwrap();
        fs4::FileExt::lock(&lock).unwrap();
        lock
    }

    const FILE: &str = r#"{"phase":"building","files":5,"folders":2,"bytes":99,"errors":1,"recent_dir":"/x","started_ms":1000,"pid":42,"trigger":"timer","previous_entries":null}"#;

    #[test]
    fn a_progress_file_without_a_held_lock_is_ignored_and_deleted() {
        let d = dirs();
        fs::write(progress_file(&d), FILE).unwrap();
        assert!(running_updates(d.runtime.path(), d.data.path()).is_empty());
        assert!(!progress_file(&d).exists());
    }

    #[test]
    fn a_progress_file_with_a_held_lock_is_listed() {
        let d = dirs();
        fs::write(progress_file(&d), FILE).unwrap();
        let _lock = hold_lock(&d);
        let list = running_updates(d.runtime.path(), d.data.path());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].database, "test");
        assert_eq!(list[0].pid, 42);
        assert_eq!(list[0].trigger, UpdateTrigger::Timer);
        assert!(!list[0].started_by_hand());
        assert_eq!(list[0].previous_entries, None);
        assert_eq!(list[0].progress.phase, UpdatePhase::Building);
        assert_eq!(
            (
                list[0].progress.files,
                list[0].progress.folders,
                list[0].progress.bytes
            ),
            (5, 2, 99)
        );
        assert_eq!(list[0].progress.errors, 1);
        assert_eq!(list[0].progress.recent_dir, "/x");
        assert!(progress_file(&d).exists());
    }

    #[test]
    fn an_update_refused_the_lock_leaves_the_stop_and_progress_files_alone() {
        let d = dirs();
        let config = config(&d);
        let _lock = hold_lock(&d);
        fs::write(d.runtime.path().join("test.stop"), b"").unwrap();
        fs::write(progress_file(&d), FILE).unwrap();
        let result = update_published(
            config.database("test").unwrap(),
            d.data.path(),
            d.runtime.path(),
            UpdateTrigger::Hand,
            &UpdateOptions::default(),
        );
        assert!(matches!(result, Err(UpdateError::Locked)), "{result:?}");
        assert!(d.runtime.path().join("test.stop").exists());
        assert!(progress_file(&d).exists());
    }

    #[test]
    fn an_update_waiting_for_the_lock_does_not_consume_the_stop_file() {
        let d = dirs();
        let config = config(&d);
        let lock = hold_lock(&d);
        let stop = d.runtime.path().join("test.stop");
        fs::write(&stop, b"").unwrap();
        let polls = std::sync::atomic::AtomicU64::new(0);
        let polled = || {
            polls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        };
        let waiting = UpdateOptions::default()
            .wait(true)
            .poll_interval(Duration::from_millis(5))
            .polled(&polled);
        std::thread::scope(|s| {
            let run = s.spawn(|| {
                update_published(
                    config.database("test").unwrap(),
                    d.data.path(),
                    d.runtime.path(),
                    UpdateTrigger::Hand,
                    &waiting,
                )
            });
            // after several stop polls: an unarmed poller would have taken it
            crate::common::until("the poller polls while waiting", || {
                polls.load(std::sync::atomic::Ordering::SeqCst) >= 5
            });
            assert!(stop.exists(), "the waiting Update ate the stop request");
            drop(lock);
            // it then runs to the end: the stale request was not for it
            assert!(run.join().unwrap().is_ok());
        });
        assert!(!stop.exists());
    }

    #[test]
    fn a_held_lock_with_an_unreadable_progress_file_is_still_listed() {
        let d = dirs();
        fs::write(progress_file(&d), "{ torn").unwrap();
        let _lock = hold_lock(&d);
        let list = running_updates(d.runtime.path(), d.data.path());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].database, "test");
        assert_eq!(list[0].progress.files, 0);
        assert!(progress_file(&d).exists());
    }

    #[test]
    fn stop_on_an_idle_database_says_not_running_and_leaves_no_file() {
        let d = dirs();
        assert!(!request_stop(d.runtime.path(), d.data.path(), "test").unwrap());
        assert!(!d.runtime.path().join("test.stop").exists());
        assert!(wait_until_idle(
            d.data.path(),
            "test",
            Duration::from_secs(1)
        ));
    }

    #[test]
    fn wait_until_idle_times_out_while_the_lock_is_held() {
        let d = dirs();
        let lock = hold_lock(&d);
        assert!(!wait_until_idle(
            d.data.path(),
            "test",
            Duration::from_millis(20)
        ));
        drop(lock);
        assert!(wait_until_idle(
            d.data.path(),
            "test",
            Duration::from_secs(1)
        ));
    }
}

#[test]
fn each_root_reports_its_start_and_finish_with_entries_and_elapsed_time_on_the_clock() {
    use locate64_core::{RootProgress, UpdateOptions, update_with};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;
    let s = setup();
    fs::write(s.tree.path().join("a.txt"), b"1").unwrap();
    let config = Config::parse(&toml_for(s.tree.path(), Some("/r"), &[], true)).unwrap();
    let events = Mutex::new(Vec::new());
    let sink = |p: RootProgress<'_>| {
        events.lock().unwrap().push(match p {
            RootProgress::Started { published_path } => format!("start {published_path}"),
            RootProgress::Finished {
                published_path,
                entries,
                elapsed,
            } => format!("finish {published_path} {entries} {}", elapsed.as_secs()),
        });
    };
    // the clock moves one second each time it is read
    let ticks = AtomicU64::new(0);
    let clock = || Duration::from_secs(ticks.fetch_add(1, Ordering::Relaxed));
    update_with(
        config.database("test").unwrap(),
        s.data.path(),
        &UpdateOptions::default().roots(&sink).clock(&clock),
    )
    .unwrap();
    let events = events.into_inner().unwrap();
    assert_eq!(events[0], "start /r");
    let finish = &events[1];
    assert!(finish.starts_with("finish /r 2 "), "{finish}");
    assert!(
        finish.rsplit(' ').next().unwrap().parse::<u64>().unwrap() >= 1,
        "{finish}"
    );
    assert_eq!(events.len(), 2);
}

/// The scan runs on the Update's own threads, never on rayon's global pool:
/// a scan held up by slow storage must not starve the searches that run on
/// the global pool meanwhile.
#[test]
fn the_scan_runs_on_the_updates_own_threads_not_the_global_pool() {
    use locate64_core::{RootProgress, UpdateOptions, update_with};
    use std::sync::Mutex;
    let s = setup();
    fs::create_dir(s.tree.path().join("sub")).unwrap();
    fs::write(s.tree.path().join("sub/a.txt"), "a").unwrap();
    let config = Config::parse(&toml_for(s.tree.path(), None, &[], true)).unwrap();
    let names = Mutex::new(Vec::new());
    let sink = |p: RootProgress<'_>| {
        if let RootProgress::Started { .. } = p {
            names
                .lock()
                .unwrap()
                .push(std::thread::current().name().map(str::to_string));
        }
    };
    update_with(
        config.database("test").unwrap(),
        s.data.path(),
        &UpdateOptions::default().roots(&sink),
    )
    .unwrap();
    let names = names.into_inner().unwrap();
    assert!(!names.is_empty());
    for name in names {
        assert!(
            name.as_deref()
                .is_some_and(|n| n.starts_with("locate64-update")),
            "scanned on {name:?}"
        );
    }
}
