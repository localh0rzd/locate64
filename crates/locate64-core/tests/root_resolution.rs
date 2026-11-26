//! Resolving an Entry's Published path back to a file the way the scan chose
//! it: `roots_covering` order plus each Root's exclusions.
#![cfg(feature = "native")]
use locate64_core::{Config, EntryKind, roots_covering, scan};
use std::fs;
use std::path::Path;

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn every_scanned_file_resolves_to_a_file_of_its_size_through_the_roots_covering_order() {
    let dir = tempfile::tempdir().unwrap();
    let (outer, inner, third) = (
        dir.path().join("outer"),
        dir.path().join("inner"),
        dir.path().join("third"),
    );
    write(&outer.join("a.txt"), b"outer a");
    write(&outer.join("deep/shared.txt"), b"outer shared");
    write(&outer.join("deep/x.key"), b"outer key");
    // the inner Root is deeper: it loses shared.txt and x.key, excludes *.key
    write(&inner.join("shared.txt"), b"inner shared!!");
    write(&inner.join("x.key"), b"inner key!!");
    write(&inner.join("own.txt"), b"inner own");
    write(&inner.join("own.key"), b"hidden");
    // a Root at the same depth as the outer one, listed after it
    write(&third.join("t.txt"), b"third");
    // the longer name is listed first, to show order is by depth
    let toml = format!(
        "[databases.d]\n\
         [[databases.d.roots]]\nscan_path = '{}'\npublished_path = '/p/deep'\nexclude = ['*.key']\n\
         [[databases.d.roots]]\nscan_path = '{}'\npublished_path = '/p'\n\
         [[databases.d.roots]]\nscan_path = '{}'\npublished_path = '/q'\n",
        inner.display(),
        outer.display(),
        third.display()
    );
    let config = Config::parse(&toml).unwrap();
    let def = &config.databases()[0];
    let entries = scan(def).unwrap().entries;
    let published: Vec<&str> = def.roots().iter().map(|r| r.published_path()).collect();

    let files: Vec<_> = entries
        .iter()
        .filter(|e| e.kind == EntryKind::File)
        .collect();
    assert!(files.iter().any(|e| e.published_path == "/p/deep/own.txt"));
    assert!(files.iter().any(|e| e.published_path == "/p/deep/x.key"));
    assert!(!files.iter().any(|e| e.published_path == "/p/deep/own.key"));
    for e in files {
        let found = roots_covering(&published, &e.published_path)
            .into_iter()
            .find_map(|(i, relative)| {
                let root = &def.roots()[i];
                let depth = relative.split('/').count();
                if relative
                    .split('/')
                    .enumerate()
                    .scan(String::new(), |acc, (n, s)| {
                        if !acc.is_empty() {
                            acc.push('/');
                        }
                        acc.push_str(s);
                        Some(root.excludes(acc, n + 1 < depth))
                    })
                    .any(|excluded| excluded)
                {
                    return None;
                }
                fs::metadata(root.scan_path().join(&relative)).ok()
            });
        let metadata = found.unwrap_or_else(|| panic!("{} resolves to no file", e.published_path));
        assert_eq!(metadata.len(), e.size, "{}", e.published_path);
    }
}
