//! The deterministic synthetic tree shared by the search bench and the wasm
//! bench example (included with `#[path]`, so it is not a target of its own).
#![allow(dead_code)]

use locate64_core::{Entry, EntryFlags, EntryKind, IndexBuilder};

/// The Queries both benches time, as (name, text). All but `substring_rare` have Hits in the
/// synthetic tree. `ext:` takes commas; path terms starting with `/` match the whole Published
/// path, so the last one is a path Query; plain terms would match the name only.
pub const QUERIES: &[(&str, &str)] = &[
    ("substring", "report"),
    ("substring_rare", "holiday_Éclair"),
    ("glob", "IMG*.jpg"),
    ("regex", r"regex:^(IMG|Screenshot)[_-]\d{4}"),
    (
        "modifiers",
        "ext:jpg,png size:>10M modified:>2018-01 -backup type:file",
    ),
    ("path", "/Photos /projects draft"),
    ("path_modifier", "path:Photos draft"),
    // Nothing cheap to run first: every Entry builds its path.
    ("path_only", "path:Photos"),
];

/// Extra Queries for a Transform Index (`synthetic_bytes_with_transform`): `eclair` matches the
/// Folded name of `Éclair...` only, so it exercises Folded-name matching.
pub const TRANSFORM_QUERIES: &[(&str, &str)] = &[
    ("folded_substring", "eclair"),
    ("folded_glob", "eclair*.pdf"),
    ("folded_and_plain", "eclair draft"),
];

/// A tiny deterministic generator (xorshift64*), so every run builds the same Index.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 11) as usize % n
    }
}

const STEMS: &[&str] = &[
    "report",
    "IMG",
    "notes",
    "invoice",
    "holiday",
    "backup",
    "main",
    "index",
    "config",
    "photo",
    "Screenshot",
    "archive",
    "draft",
    "final",
    "readme",
    "data",
    "log",
    "movie",
    "song",
    "Éclair",
];
const EXTS: &[&str] = &[
    "txt", "jpg", "pdf", "rs", "mkv", "mp3", "log", "json", "png", "zip", "docx", "md",
];
const DIRS: &[&str] = &[
    "src", "docs", "Photos", "tmp", "build", "Music", "Videos", "projects", "work", "old", "misc",
];

/// A tree about 1 Entry in 40 of which is a directory, up to 9 levels deep,
/// with file names of 8-30 bytes: roughly a home directory or file server.
pub fn synthetic_bytes(entries: usize) -> Vec<u8> {
    synthetic_bytes_with(entries, None)
}

/// [`synthetic_bytes`] with accent folding, so every Entry has a Folded name.
pub fn synthetic_bytes_with_transform(entries: usize) -> Vec<u8> {
    synthetic_bytes_with(entries, Some(BENCH_TRANSFORM_ID))
}

fn synthetic_bytes_with(entries: usize, transform: Option<&str>) -> Vec<u8> {
    let mut builder = IndexBuilder::new();
    if let Some(id) = transform {
        builder = builder.transform_id(id);
    }
    for_each_synthetic(entries, |e| builder.add(e));
    builder.build().expect("synthetic tree builds")
}

/// The Transform ID the benches use: accent folding.
pub const BENCH_TRANSFORM_ID: &str = "und-t-und-latn-d0-ascii";

/// Calls `add` with every Entry of the synthetic tree, in generation order.
pub fn for_each_synthetic(entries: usize, mut add: impl FnMut(Entry)) {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let dir = |path: String| Entry {
        published_path: path,
        kind: EntryKind::Dir,
        size: 0,
        mtime: 1_600_000_000,
        btime: None,
        flags: EntryFlags::default(),
    };
    let mut dirs: Vec<(String, usize)> = vec![("/data".into(), 1)];
    add(dir("/data".into()));
    for n in 1..entries {
        let (parent, depth) = {
            // Favour recent directories so the tree gets deep as well as wide.
            let recent = dirs.len().min(64);
            let k = if rng.below(4) == 0 {
                rng.below(dirs.len())
            } else {
                dirs.len() - 1 - rng.below(recent)
            };
            dirs[k].clone()
        };
        if n % 40 == 0 && depth < 9 {
            let path = format!("{parent}/{}{}", DIRS[rng.below(DIRS.len())], dirs.len());
            dirs.push((path.clone(), depth + 1));
            add(dir(path));
        } else {
            let mut name = format!(
                "{}{}{}",
                STEMS[rng.below(STEMS.len())],
                ["_", "-", " ", ""][rng.below(4)],
                n
            );
            if rng.below(3) == 0 {
                name.push_str(&format!("_{}", STEMS[rng.below(STEMS.len())]));
            }
            add(Entry {
                published_path: format!("{parent}/{name}.{}", EXTS[rng.below(EXTS.len())]),
                kind: EntryKind::File,
                size: rng.next() % (50 << 20),
                mtime: 1_500_000_000 + (rng.next() % 200_000_000) as i64,
                btime: None,
                flags: EntryFlags::default(),
            });
        }
    }
}
