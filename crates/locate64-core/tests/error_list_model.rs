//! The Error list window's model: errors grouped by message and folder.
use locate64_core::{ErrorList, ErrorListEvent, ErrorListModel, ErrorRow, ErrorRowKind, PathError};

fn model(errors: &[(&str, &str)]) -> ErrorListModel {
    ErrorListModel::new(ErrorList {
        index_version: 1,
        errors: errors
            .iter()
            .map(|&(path, message)| PathError {
                path: path.into(),
                message: message.into(),
            })
            .collect(),
    })
}

/// A model whose errors all have one message.
fn denied(paths: &[&str]) -> ErrorListModel {
    let errors: Vec<_> = paths.iter().map(|&p| (p, "denied")).collect();
    model(&errors)
}

fn all(m: &ErrorListModel) -> Vec<ErrorRow> {
    m.rows(0, m.row_count())
}

/// The rows as indented text: `+` closed, `-` open, `.` a single error.
fn shown(m: &ErrorListModel) -> Vec<String> {
    all(m)
        .iter()
        .map(|r| {
            let mark = match (r.kind, r.open) {
                (ErrorRowKind::Path, _) => '.',
                (_, true) => '-',
                (_, false) => '+',
            };
            format!(
                "{}{mark} {} {}",
                "  ".repeat(r.depth as usize),
                r.label,
                r.count
            )
        })
        .collect()
}

#[test]
fn errors_are_grouped_by_message_largest_group_first_all_closed() {
    let m = model(&[
        ("/a/1", "io error"),
        ("/a/2", "denied"),
        ("/a/3", "denied"),
        ("/a/4", "busy"),
    ]);
    assert_eq!(shown(&m), ["+ denied 2", "+ busy 1", "+ io error 1"]);
    assert_eq!(m.row_count(), 3);
}

/// Opens or closes the row with this label.
fn toggle(m: &mut ErrorListModel, label: &str) {
    let id = all(m).iter().find(|r| r.label == label).unwrap().id;
    m.dispatch(ErrorListEvent::Toggle { id });
}

#[test]
fn a_single_message_group_starts_open_and_a_single_child_chain_is_one_row() {
    let m = denied(&[
        "/home/x/.cache/foo/bar/1",
        "/home/x/.cache/foo/bar/2",
        "/home/x/.cache/foo/bar/3",
        "/home/x/.cache/foo/bar/4",
    ]);
    assert_eq!(shown(&m), ["- denied 4", "  + /home/x/.cache/foo/bar 4"]);
}

#[test]
fn folders_and_paths_are_ordered_by_count_then_name() {
    let mut m = denied(&[
        "/r/zz/1", "/r/zz/2", "/r/bb/1", "/r/bb/2", "/r/aa/1", "/r/aa/2", "/r/aa/3", "/r/aa/4",
        "/r/c", "/r/a",
    ]);
    toggle(&mut m, "/r");
    assert_eq!(
        shown(&m),
        [
            "- denied 10",
            "  - /r 10",
            "    + aa 4",
            "    + bb 2",
            "    + zz 2",
            "    . a 1",
            "    . c 1",
        ]
    );
}

#[test]
fn a_folder_with_three_errors_lists_their_paths_and_one_with_four_splits() {
    let mut m = denied(&[
        "/r/three/p/1",
        "/r/three/q/2",
        "/r/three/q/3",
        "/r/four/p/1",
        "/r/four/p/2",
        "/r/four/q/3",
        "/r/four/q/4",
    ]);
    toggle(&mut m, "/r");
    toggle(&mut m, "three");
    toggle(&mut m, "four");
    assert_eq!(
        shown(&m),
        [
            "- denied 7",
            "  - /r 7",
            "    - four 4",
            "      + p 2",
            "      + q 2",
            "    - three 3",
            "      . p/1 1",
            "      . q/2 1",
            "      . q/3 1",
        ]
    );
    let rows = all(&m);
    assert_eq!(rows[2].path, "/r/four");
    assert_eq!(rows[2].message, "denied");
    assert_eq!(rows[6].path, "/r/three/p/1");
}

#[test]
fn a_folders_own_error_is_counted_in_it_and_listed_first() {
    let mut m = denied(&["/r/d", "/r/d/a/1", "/r/d/a/2", "/r/d/b", "/r/d/c"]);
    assert_eq!(shown(&m), ["- denied 5", "  + /r/d 5"]);
    toggle(&mut m, "/r/d");
    assert_eq!(
        shown(&m),
        [
            "- denied 5",
            "  - /r/d 5",
            "    . /r/d 1",
            "    + a 2",
            "    . b 1",
            "    . c 1",
        ]
    );
}

#[test]
fn folders_apart_at_the_top_each_get_a_row_and_closing_keeps_what_was_open() {
    let mut m = denied(&[
        "/mnt/nas/1",
        "/mnt/nas/2",
        "/mnt/nas/3",
        "/mnt/nas/4",
        "/home/1",
    ]);
    assert_eq!(shown(&m), ["- denied 5", "  + /mnt/nas 4", "  . /home/1 1"]);
    toggle(&mut m, "/mnt/nas");
    toggle(&mut m, "denied");
    assert_eq!(shown(&m), ["+ denied 5"]);
    toggle(&mut m, "denied");
    assert_eq!(m.row_count(), 7);
}

fn filter(m: &mut ErrorListModel, text: &str) {
    m.dispatch(ErrorListEvent::SetFilter { text: text.into() });
}

#[test]
fn the_filter_matches_path_or_message_ignoring_case_and_regroups() {
    let mut m = model(&[
        ("/a/Straße/1", "denied"),
        ("/a/Straße/2", "denied"),
        ("/a/other", "denied"),
        ("/b/x", "Input/output error"),
        ("/b/y", "Input/output error"),
    ]);
    assert_eq!(shown(&m), ["+ denied 3", "+ Input/output error 2"]);

    // one group is left, so it opens
    filter(&mut m, "STRASSE");
    assert_eq!(shown(&m), ["- denied 2", "  + /a/Straße 2"]);

    filter(&mut m, "OUTPUT");
    assert_eq!(shown(&m), ["- Input/output error 2", "  + /b 2"]);

    filter(&mut m, "no such text");
    assert_eq!(m.row_count(), 0);
    assert_eq!(m.rows(0, 50), []);
    assert_eq!(m.copy_all(), "");

    filter(&mut m, "");
    assert_eq!(shown(&m), ["+ denied 3", "+ Input/output error 2"]);
}

#[test]
fn a_row_id_from_before_a_filter_toggles_nothing_afterwards() {
    let mut m = model(&[("/a/1", "denied"), ("/b/2", "busy")]);
    let old: Vec<u32> = all(&m).iter().map(|r| r.id).collect();
    filter(&mut m, "/");
    for id in old {
        m.dispatch(ErrorListEvent::Toggle { id });
    }
    assert_eq!(shown(&m), ["+ busy 1", "+ denied 1"]);
}

#[test]
fn row_windows_are_slices_of_the_visible_list_and_later_rows_shift() {
    let paths: Vec<String> = (10..30).map(|i| format!("/r/a/{i}")).collect();
    let mut errors: Vec<&str> = paths.iter().map(String::as_str).collect();
    errors.extend(["/r/b/1", "/r/b/2"]);
    let mut m = denied(&errors);
    toggle(&mut m, "/r");
    // group, /r, a, b
    assert_eq!(m.row_count(), 4);
    let b = m.rows(3, 4).remove(0);
    assert_eq!((b.label.as_str(), b.open), ("b", false));

    toggle(&mut m, "a");
    assert_eq!(m.row_count(), 24);
    let labels =
        |start, end| -> Vec<String> { m.rows(start, end).into_iter().map(|r| r.label).collect() };
    assert_eq!(labels(0, 4), ["denied", "/r", "a", "10"]);
    assert_eq!(labels(10, 13), ["17", "18", "19"]);
    assert_eq!(labels(22, 24), ["29", "b"]);
    // a window reaching past the end is cut there
    assert_eq!(labels(23, 99), ["b"]);
    assert_eq!(labels(30, 40), [""; 0]);
    assert_eq!(m.rows(23, 24)[0].id, b.id);

    toggle(&mut m, "a");
    assert_eq!(m.row_count(), 4);
    assert_eq!(m.rows(3, 4), [b]);
}

#[test]
fn copy_all_gives_the_filtered_errors_in_the_lists_order_one_per_line() {
    let mut m = model(&[
        ("/a/1", "denied"),
        ("/b/new\nline\r", "io error"),
        (r"C:\dir\f", "denied"),
    ]);
    let text = "/a/1: denied\n/b/new\\nline\\r: io error\nC:\\dir\\f: denied\n";
    assert_eq!(m.copy_all(), text);
    // open rows do not change it
    toggle(&mut m, "denied");
    assert_eq!(m.copy_all(), text);
    filter(&mut m, "DENIED");
    assert_eq!(m.copy_all(), "/a/1: denied\nC:\\dir\\f: denied\n");
}

#[test]
fn windows_paths_group_by_either_separator_and_show_as_written() {
    let mut m = denied(&[
        r"C:\Users\x\a\1",
        r"C:\Users\x\a\2",
        "C:/Users/x/b/3",
        r"C:/Users/x\b\4",
        r"D:\5",
        r"\\host\share\d\6",
        r"\\host\share\d\7",
    ]);
    assert_eq!(
        shown(&m),
        [
            "- denied 7",
            r"  + C:\Users\x 4",
            r"  + \\host\share\d 2",
            r"  . D:\5 1",
        ]
    );
    toggle(&mut m, r"C:\Users\x");
    assert_eq!(all(&m)[2].path, r"C:\Users\x\a");
    assert_eq!(
        shown(&m)[1..4],
        [r"  - C:\Users\x 4", "    + a 2", "    + b 2",]
    );
}

#[test]
fn a_backslash_in_a_unix_name_is_not_a_separator() {
    let mut m = denied(&[
        r"/a/b\c/1",
        r"/a/b\d/2",
        r"/a/b\d/3",
        r"/a/b\d/4",
        r"/a/b\d/5",
    ]);
    toggle(&mut m, "/a");
    assert_eq!(
        shown(&m),
        ["- denied 5", "  - /a 5", r"    + b\d 4", r"    . b\c/1 1"]
    );
}

#[test]
fn paths_without_separators_and_roots_are_all_counted() {
    let mut m = denied(&[
        "plain",
        "plain/under",
        "other",
        "/",
        r"C:\",
        r"C:\x",
        r"\\host",
    ]);
    let top = shown(&m);
    assert_eq!(
        top,
        [
            "- denied 7",
            "  + C: 2",
            "  + plain 2",
            r"  . / 1",
            r"  . \\host 1",
            "  . other 1",
        ]
    );
    toggle(&mut m, "C:");
    toggle(&mut m, "plain");
    let paths: Vec<String> = all(&m)
        .into_iter()
        .filter(|r| r.kind == ErrorRowKind::Path)
        .map(|r| r.path)
        .collect();
    assert_eq!(
        paths,
        [
            r"C:\",
            r"C:\x",
            "plain",
            "plain/under",
            "/",
            r"\\host",
            "other"
        ]
    );
}

/// Debug build: the bound only catches work that grows with the square.
#[test]
fn two_hundred_thousand_errors_group_filter_and_serve_a_window_in_time() {
    let errors: Vec<PathError> = (0..200_000)
        .map(|i| PathError {
            path: match i {
                0..170_000 => format!("/home/x/.cache/foo/bar/file-{i}"),
                _ => format!("/srv/data/{}/{}/{i}", i % 100, i % 1000),
            },
            message: if i % 50 == 0 {
                "Input/output error".into()
            } else {
                "Permission denied".into()
            },
        })
        .collect();
    let start = std::time::Instant::now();
    let mut m = ErrorListModel::new(ErrorList {
        index_version: 1,
        errors,
    });
    toggle(&mut m, "Permission denied");
    toggle(&mut m, "/home/x/.cache/foo/bar");
    let count = m.row_count();
    assert!(count > 160_000);
    assert_eq!(m.rows(count / 2, count / 2 + 50).len(), 50);
    filter(&mut m, "FILE-1");
    assert!(m.row_count() > 0);
    assert!(m.copy_all().lines().count() > 10_000);
    filter(&mut m, "");
    assert_eq!(m.row_count(), 2);
    assert_eq!(all(&m).iter().map(|r| r.count).sum::<u32>(), 200_000);
    let took = start.elapsed();
    assert!(took.as_secs() < 60, "took {took:?}");
}

/// Every group and folder holds as many errors as the paths inside it.
#[test]
fn counts_add_up_at_every_level() {
    let mut m = model(&[
        ("/a", "m"),
        ("/a/", "m"),
        ("/a//b/c", "m"),
        ("/a/b", "m"),
        ("/a/b/d/e", "m"),
        ("/a/b/d/f", "m"),
        ("/a/g", "m"),
        ("relative", "m"),
        ("relative", "n"),
        (r"C:\", "n"),
        (r"C:\x\y", "n"),
        (r"C:\x\z", "n"),
        (r"\\h\s", "n"),
        (r"\\h\s\t", "n"),
        ("//h/s/u", "n"),
        ("/", "n"),
        ("", "n"),
    ]);
    // open everything
    while let Some(id) = all(&m)
        .iter()
        .find(|r| r.kind != ErrorRowKind::Path && !r.open)
        .map(|r| r.id)
    {
        m.dispatch(ErrorListEvent::Toggle { id });
    }
    let rows = all(&m);
    for (i, row) in rows.iter().enumerate() {
        if row.kind == ErrorRowKind::Path {
            continue;
        }
        let inside = rows[i + 1..]
            .iter()
            .take_while(|r| r.depth > row.depth)
            .filter(|r| r.kind == ErrorRowKind::Path)
            .count();
        assert_eq!(inside, row.count as usize, "{row:?}");
    }
    let paths = rows.iter().filter(|r| r.kind == ErrorRowKind::Path);
    assert_eq!(paths.count(), 17);
}

#[test]
fn error_count_is_how_many_errors_the_filter_keeps() {
    let mut m = model(&[("/a/1", "denied"), ("/a/2", "denied"), ("/b", "busy")]);
    assert_eq!(m.error_count(), 3);
    filter(&mut m, "a/");
    assert_eq!(m.error_count(), 2);
    filter(&mut m, "no such text");
    assert_eq!(m.error_count(), 0);
}

/// Byte order puts `a-b` between `a` and `a/x`; the grouping must not.
#[test]
fn a_name_that_sorts_between_a_folder_and_what_is_below_it_splits_nothing() {
    let mut m = denied(&["/r/a", "/r/a-b", "/r/a/x", "/r/a/y", "/r/a/z"]);
    toggle(&mut m, "/r");
    assert_eq!(
        shown(&m),
        ["- denied 5", "  - /r 5", "    + a 4", "    . a-b 1"]
    );
}

#[test]
fn a_filtered_tree_splits_where_the_kept_errors_do() {
    let mut m = denied(&[
        "/r/p/q/keep1",
        "/r/p/q/keep2",
        "/r/p/drop",
        "/r/p/s/keep3",
        "/r/p/s/keep4",
        "/z/drop",
    ]);
    filter(&mut m, "keep");
    toggle(&mut m, "/r/p");
    assert_eq!(
        shown(&m),
        ["- denied 4", "  - /r/p 4", "    + q 2", "    + s 2"]
    );
}

/// 500 errors, each 40 folders further down one path 20,000 deep. It runs on a
/// stack too small for anything that takes a frame per level of the tree.
#[test]
fn a_very_deeply_nested_list_is_grouped_opened_and_filtered() {
    let thread = std::thread::Builder::new().stack_size(128 * 1024);
    thread.spawn(deeply_nested).unwrap().join().unwrap();
}

fn deeply_nested() {
    let errors: Vec<String> = (1..=500).map(|i| "/a".repeat(i * 40)).collect();
    let paths: Vec<&str> = errors.iter().map(String::as_str).collect();
    let mut m = denied(&paths);
    // open the folder at the end until none is left
    loop {
        let last = m.rows(m.row_count() - 1, m.row_count()).remove(0);
        if last.kind != ErrorRowKind::Folder || last.open {
            break;
        }
        m.dispatch(ErrorListEvent::Toggle { id: last.id });
    }
    // the group; 497 folders, each with its own error; one more folder with
    // the last three as paths
    let rows = m.row_count();
    assert_eq!(rows, 1 + 497 * 2 + 4);
    assert_eq!(m.rows(rows - 1, rows)[0].depth, 499);
    filter(&mut m, "a/a");
    assert_eq!(m.error_count(), 500);
    assert_eq!(m.copy_all().lines().count(), 500);
}

/// A seeded random comparison with a plain recursive grouping: short names,
/// few of them, so that paths share folders, repeat and sit on one another.
/// A failure names the seed.
mod random {
    use super::*;
    use std::collections::BTreeMap;

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
        fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
            of[self.below(of.len())]
        }
    }

    fn path(rng: &mut Rng) -> String {
        let heads = ["/", "", r"C:\", "C:/", "C:", r"\\h\", "//h/", r"\"];
        let names = ["a", "b", "A", "-", "a-b", "ß", "İ", "é"];
        let mut path = rng.pick(&heads).to_string();
        for i in 0..rng.below(5) {
            if i > 0 {
                path += rng.pick(&["/", "/", "/", "//", r"\"]);
            }
            path += rng.pick(&names);
        }
        if rng.below(8) == 0 {
            path += rng.pick(&["/", r"\"]);
        }
        path
    }

    fn separators(path: &str) -> &'static [char] {
        let mut chars = path.chars();
        let drive = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.next() == Some(':')
            && matches!(chars.next(), None | Some('/' | '\\'));
        if drive || path.starts_with(r"\\") || path.starts_with("//") {
            &['/', '\\']
        } else {
            &['/']
        }
    }

    /// Each segment's name and where it ends.
    fn segments(path: &str) -> Vec<(&str, usize)> {
        let seps = separators(path);
        let mut whole = path.trim_end_matches(seps);
        if whole.is_empty() {
            whole = path;
        }
        let mut out = Vec::new();
        // leading separators belong to the first name
        let mut from = whole.len() - whole.trim_start_matches(seps).len();
        let mut start = 0;
        while let Some(at) = whole[from..].find(seps).map(|at| from + at) {
            out.push((&whole[start..at], at));
            start = whole.len() - whole[at..].trim_start_matches(seps).len();
            from = start;
        }
        out.push((&whole[start..], whole.len()));
        out
    }

    /// `path` below its first `n` segments.
    fn below(path: &str, n: usize) -> &str {
        match n {
            0 => path,
            n => path[segments(path)[n - 1].1..].trim_start_matches(separators(path)),
        }
    }

    fn names(e: &PathError) -> Vec<&str> {
        segments(&e.path).iter().map(|s| s.0).collect()
    }

    fn line(depth: usize, label: &str, path: &str, message: &str, count: usize) -> String {
        format!("{depth} {label:?} {path:?} {message} {count}")
    }

    /// The rows of a folder `at` segments deep holding `set` (indices in
    /// list order), all open.
    fn folder(all: &[PathError], set: &[usize], at: usize, depth: usize) -> Vec<String> {
        let leaf = |i: usize, depth| {
            let e = &all[i];
            let rest = below(&e.path, at);
            let label = if rest.is_empty() { &e.path } else { rest };
            line(depth, label, &e.path, &e.message, 1)
        };
        let mut rows: Vec<(usize, Vec<String>)> = Vec::new();
        let mut inside: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for &i in set {
            match names(&all[i]).get(at) {
                Some(name) => inside.entry(name).or_default().push(i),
                None => rows.push((usize::MAX, vec![leaf(i, depth)])),
            }
        }
        for set in inside.values() {
            let first = names(&all[set[0]]);
            let mut to = at + 1;
            while set.iter().all(|&i| {
                let n = names(&all[i]);
                n.len() > to && n[to] == first[to]
            }) {
                to += 1;
            }
            if set.iter().all(|&i| names(&all[i]).len() == to) {
                rows.extend(set.iter().map(|&i| (1, vec![leaf(i, depth)])));
                continue;
            }
            let sample = &all[set[0]];
            let path = &sample.path[..segments(&sample.path)[to - 1].1];
            let label = below(path, at);
            let mut lines = vec![line(depth, label, path, &sample.message, set.len())];
            if set.len() <= 3 {
                let mut sorted = set.clone();
                sorted.sort_by_key(|&i| (names(&all[i]), i));
                for i in sorted {
                    let e = &all[i];
                    let rest = below(&e.path, to);
                    let label = if rest.is_empty() { &e.path } else { rest };
                    lines.push(line(depth + 1, label, &e.path, &e.message, 1));
                }
            } else {
                lines.extend(folder(all, set, to, depth + 1));
            }
            rows.push((set.len(), lines));
        }
        // the folder's own errors first, then largest first, names in order
        rows.sort_by_key(|r| std::cmp::Reverse(r.0));
        rows.into_iter().flat_map(|r| r.1).collect()
    }

    fn reference(all: &[PathError], kept: &[usize]) -> Vec<String> {
        let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for &i in kept {
            groups.entry(&all[i].message).or_default().push(i);
        }
        let mut groups: Vec<_> = groups.into_iter().collect();
        groups.sort_by_key(|g| std::cmp::Reverse(g.1.len()));
        groups
            .into_iter()
            .flat_map(|(message, set)| {
                let mut lines = vec![line(0, message, "", message, set.len())];
                lines.extend(folder(all, &set, 0, 1));
                lines
            })
            .collect()
    }

    fn fold(text: &str) -> String {
        locate64_core::nfc(&caseless::default_case_fold_str(text))
    }

    fn run(seed: u64) {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let messages = ["x", "ß y", "z"];
        let messages = &messages[..1 + rng.below(3)];
        let mut errors: Vec<PathError> = Vec::new();
        for _ in 0..rng.below(31) {
            let path = match errors.len() {
                n if n > 0 && rng.below(6) == 0 => errors[rng.below(n)].path.clone(),
                _ => path(&mut rng),
            };
            let message = rng.pick(messages).into();
            errors.push(PathError { path, message });
        }
        let mut m = ErrorListModel::new(ErrorList {
            index_version: 1,
            errors: errors.clone(),
        });

        let filters = [
            "", "a", "A", "b/", "ß", "SS", "İ", "é", "É", "y", "-", "/", r"\",
        ];
        for step in 0..5 {
            let text = if step == 0 { "" } else { rng.pick(&filters) };
            filter(&mut m, text);
            // some rows opened and closed before all are opened
            for _ in 0..rng.below(6) {
                if m.row_count() > 0 {
                    let at = rng.below(m.row_count());
                    let id = m.rows(at, at + 1)[0].id;
                    m.dispatch(ErrorListEvent::Toggle { id });
                }
            }
            while let Some(row) = all(&m)
                .iter()
                .find(|r| r.kind != ErrorRowKind::Path && !r.open)
            {
                m.dispatch(ErrorListEvent::Toggle { id: row.id });
            }

            let needle = fold(text);
            let kept: Vec<usize> = (0..errors.len())
                .filter(|&i| {
                    let e = &errors[i];
                    fold(&e.path).contains(&needle) || fold(&e.message).contains(&needle)
                })
                .collect();
            let rows: Vec<String> = all(&m)
                .iter()
                .map(|r| {
                    line(
                        r.depth as usize,
                        &r.label,
                        &r.path,
                        &r.message,
                        r.count as usize,
                    )
                })
                .collect();
            let context = format!("seed {seed}, filter {text:?}, errors {errors:#?}");
            assert_eq!(rows, reference(&errors, &kept), "{context}");
            assert_eq!(m.error_count(), kept.len(), "{context}");
            let copied: String = kept
                .iter()
                .map(|&i| format!("{}: {}\n", errors[i].path, errors[i].message))
                .collect();
            assert_eq!(m.copy_all(), copied, "{context}");
        }
    }

    #[test]
    fn random_lists_group_as_a_plain_recursive_grouping_does() {
        (1..=400).for_each(run);
    }
}

#[test]
fn a_row_knows_the_row_it_is_in() {
    let mut m = model(&[
        ("/r/aa/1", "denied"),
        ("/r/aa/2", "denied"),
        ("/r/aa/3", "denied"),
        ("/r/aa/4", "denied"),
        ("/r/b", "denied"),
        ("/q", "io error"),
    ]);
    toggle(&mut m, "denied");
    toggle(&mut m, "/r");
    toggle(&mut m, "aa");
    assert_eq!(
        shown(&m),
        [
            "- denied 5",
            "  - /r 5",
            "    - aa 4",
            "      . 1 1",
            "      . 2 1",
            "      . 3 1",
            "      . 4 1",
            "    . b 1",
            "+ io error 1",
        ]
    );
    let parents: Vec<_> = (0..m.row_count() + 1).map(|at| m.parent_row(at)).collect();
    let expected = [
        None,
        Some(0),
        Some(1),
        Some(2),
        Some(2),
        Some(2),
        Some(2),
        Some(1),
        None,
        None,
    ];
    assert_eq!(parents, expected);
}

/// The pieces of the last row's label, once the only group is open.
fn pieces(path: &str) -> (String, String) {
    let m = denied(&[path]);
    let row = all(&m).pop().unwrap();
    assert_eq!(format!("{}{}", row.head, row.tail), row.label);
    (row.head, row.tail)
}

fn split(head: &str, tail: &str) -> (String, String) {
    (head.into(), tail.into())
}

#[test]
fn a_label_is_cut_before_its_last_name_or_inside_a_long_one() {
    assert_eq!(pieces("photos/raw"), split("photos", "/raw"));
    assert_eq!(pieces("d000"), split("", "d000"));
    assert_eq!(pieces("/r"), split("", "/r"));
    let x = |n| "x".repeat(n);
    assert_eq!(
        pieces(&format!("a/{}", x(30))),
        split(&format!("a/{}", x(10)), &x(20))
    );
    // characters are counted, not bytes
    let name = "\u{e4}".repeat(30);
    assert_eq!(pieces(&name), split(&name[..20], &name[20..]));
}

#[test]
fn a_backslash_cuts_a_label_of_a_windows_path_only() {
    assert_eq!(pieces(r"C:\Users\x\a b"), split(r"C:\Users\x", r"\a b"));
    assert_eq!(pieces(r"/srv/odd\name"), split("/srv", r"/odd\name"));
    // below a folder row, the label alone does not say what kind of path it is
    let paths = [r"C:\r\one\two", r"C:\r\b", r"C:\r\c", r"C:\r\d"];
    let mut m = denied(&paths);
    toggle(&mut m, r"C:\r");
    let row = all(&m).into_iter().find(|r| r.path == paths[0]).unwrap();
    assert_eq!((row.head.as_str(), row.tail.as_str()), ("one", r"\two"));
}

#[test]
fn a_label_with_right_to_left_characters_is_not_cut() {
    for label in [
        format!("docs/\u{5de}\u{5e1}\u{5de}\u{5da}-{}", "x".repeat(30)),
        "\u{645}\u{644}\u{641}/a".to_string(),
    ] {
        assert_eq!(pieces(&label), split(&label, ""));
    }
}

#[test]
fn a_line_break_is_written_out_in_every_text_of_a_row() {
    let m = model(&[("/a\nb/c\r", "no\nway")]);
    let rows = all(&m);
    assert_eq!(rows[0].label, r"no\nway");
    assert_eq!(rows[0].head, r"no\nway");
    let row = &rows[1];
    assert_eq!(
        (row.label.as_str(), row.path.as_str(), row.message.as_str()),
        (r"/a\nb/c\r", r"/a\nb/c\r", r"no\nway")
    );
    // the written-out break is no separator of a Windows path
    let m = denied(&["C:\\dir\\a\nb"]);
    let row = all(&m).pop().unwrap();
    assert_eq!(
        (row.head.as_str(), row.tail.as_str()),
        (r"C:\dir", r"\a\nb")
    );
}
