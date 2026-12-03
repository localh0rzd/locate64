//! The deterministic synthetic tree shared by the search bench and the wasm
//! bench example (included with `#[path]`, so it is not a target of its own).
#![allow(dead_code)]

use locate64_core::{Entry, EntryFlags, EntryKind, IndexBuilder};

/// Resident-set measurement from Linux `/proc`, shared by the benches and the example.
pub mod mem {
    use std::time::Instant;

    pub fn rss_kb(field: &str) -> Option<u64> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let line = status.lines().find(|l| l.starts_with(field))?;
        line.split_whitespace().nth(1)?.parse().ok()
    }

    /// Resets the high-water mark to the current resident set.
    pub fn reset_peak() {
        let _ = std::fs::write("/proc/self/clear_refs", "5");
    }

    /// Runs `f`, returning its result, seconds taken, the MB of resident set it added at peak
    /// and the high-water mark in kB reached during it.
    pub fn step<T>(f: impl FnOnce() -> T) -> (T, f64, f64, u64) {
        reset_peak();
        let before = rss_kb("VmRSS:").unwrap_or(0);
        let started = Instant::now();
        let out = f();
        let secs = started.elapsed().as_secs_f64();
        let peak = rss_kb("VmHWM:").unwrap_or(0);
        (out, secs, peak.saturating_sub(before) as f64 / 1024.0, peak)
    }
}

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

/// A Chunk store and its Chunk list in one file, for the sync benches (`benches/export_sync.rs`
/// writes it, `examples/sync_bench.rs` and `web/tests/browser/sync-bench.mjs` read it), so
/// the big Export is built once and assembled by native, wasi and browser runs alike.
/// Layout, little-endian: u32 JSON length, the Chunk list JSON (`ChunkList::to_json`), u32 Chunk
/// count, then per Chunk 32 bytes of hash, u32 length and the stored (compressed) bytes.
pub mod pack {
    use locate64_core::{ChunkHash, ChunkList, ChunkStore, MemoryChunkStore};
    use std::io::{Read, Write};

    /// Writes the pack; returns the stored bytes of all Chunks.
    pub fn write(path: &str, list: &ChunkList, store: &MemoryChunkStore) -> std::io::Result<u64> {
        let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
        let json = list.to_json().to_string();
        out.write_all(&(json.len() as u32).to_le_bytes())?;
        out.write_all(json.as_bytes())?;
        let hashes = store.list().expect("memory store lists");
        out.write_all(&(hashes.len() as u32).to_le_bytes())?;
        let mut total = 0;
        for hash in hashes {
            let bytes = store.get(&hash).expect("gets").expect("listed");
            let hex = hash.to_hex();
            for i in 0..32 {
                out.write_all(&[u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("hex")])?;
            }
            out.write_all(&(bytes.len() as u32).to_le_bytes())?;
            out.write_all(&bytes)?;
            total += bytes.len() as u64;
        }
        out.flush()?;
        Ok(total)
    }

    /// Reads a pack Chunk by Chunk (no second copy of the file in memory): the Chunk list and a
    /// store holding its Chunks.
    pub fn read(path: &str) -> std::io::Result<(ChunkList, MemoryChunkStore)> {
        let mut input = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(path)?);
        let mut word = [0u8; 4];
        input.read_exact(&mut word)?;
        let mut json = vec![0u8; u32::from_le_bytes(word) as usize];
        input.read_exact(&mut json)?;
        let json: serde_json::Value = serde_json::from_slice(&json).expect("list json");
        let list = ChunkList::from_json(&json).expect("chunk list");
        input.read_exact(&mut word)?;
        let count = u32::from_le_bytes(word);
        let mut store = MemoryChunkStore::new();
        for _ in 0..count {
            let mut hash = [0u8; 32];
            input.read_exact(&mut hash)?;
            input.read_exact(&mut word)?;
            let mut body = vec![0u8; u32::from_le_bytes(word) as usize];
            input.read_exact(&mut body)?;
            let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
            store
                .put(ChunkHash::from_hex(&hex).expect("hash"), body)
                .expect("puts");
        }
        Ok((list, store))
    }
}
