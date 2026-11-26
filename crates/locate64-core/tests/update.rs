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
        scan.display()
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
    let root = root.to_str().unwrap().replace('\\', "/");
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
                .strip_prefix(&t.to_str().unwrap().replace('\\', "/"))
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
            scan.display()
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
        t.display()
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
        s.tree.path().display(),
        other.path().display()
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
