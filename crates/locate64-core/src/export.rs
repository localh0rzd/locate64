//! Exports, Chunks and the Synced index (ADR-0004, ADR-0007, ADR-0010).
//!
//! An Export is the Index a Rule set may see, serialized in its own format,
//! independent of the local Index format: Entries in stable path order, each
//! record holding its depth (the parent is the nearest preceding Entry one
//! level up) and its name's own length, so inserting an Entry changes only its
//! own record. Folder size is not stored; a reader derives it. A Database with
//! a Transform also has a second stream of Folded names, one record per Entry
//! in the same order, which a client may skip. Each stream is cut into Chunks by a [`Chunker`], each Chunk addressed by the
//! BLAKE3 hash of its uncompressed bytes and stored zstd-compressed in a
//! [`ChunkStore`]. A [`ChunkList`] names the Chunks of both streams of one Export, and
//! [`SyncedIndex::assemble`] rebuilds and loads it. Free of OS-specific code,
//! so it also compiles to WASM.

use crate::index::{
    BuildError, Entry, EntryFlags, EntryKind, Index, IndexBuilder, LoadError, is_ancestor,
    last_segment, parent_path,
};
use crate::rules::RuleSet;
use crate::search_window::SourceId;
use crate::search_window::server_source_id;
use crate::server_token::normal_url;
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::Arc;

/// The version of the Export byte layout and Chunk list; independent of the
/// on-disk Index format version.
pub const EXPORT_FORMAT_VERSION: u32 = 1;

/// The BLAKE3 hash of a Chunk's uncompressed bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChunkHash([u8; 32]);

impl ChunkHash {
    pub fn of(bytes: &[u8]) -> ChunkHash {
        ChunkHash(*blake3::hash(bytes).as_bytes())
    }

    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn from_hex(hex: &str) -> Option<ChunkHash> {
        if hex.len() != 64 || !hex.is_ascii() {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(ChunkHash(out))
    }
}

impl std::fmt::Debug for ChunkHash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ChunkHash({})", self.to_hex())
    }
}

impl std::fmt::Display for ChunkHash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Decides where a byte stream is cut into Chunks. The default is
/// [`ContentDefinedChunker`].
pub trait Chunker {
    /// The end offsets (exclusive, strictly increasing, the last equal to
    /// `data.len()`) of the Chunks of `data`. Empty for empty data.
    fn boundaries(&self, data: &[u8]) -> Vec<usize>;
}

/// The 256 random-looking 64-bit values of the gear hash, one per byte value:
/// splitmix64 from a fixed seed, evaluated at compile time. A constant, never
/// a runtime RNG, so every platform (native and wasm32) cuts identically.
const GEAR: [u64; 256] = {
    let mut table = [0u64; 256];
    let mut state = 0x6C6F_6361_7465_3634u64; // "locate64"
    let mut i = 0;
    while i < 256 {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        table[i] = z ^ (z >> 31);
        i += 1;
    }
    table
};

/// A gear-hash content-defined chunker in the style of FastCDC: a Chunk ends
/// where a rolling hash of the last few bytes meets a mask, never before
/// `min_size` and always by `max_size`. Cut points depend on the bytes around
/// them, not on their offset, so an insertion changes the Chunk it lands in
/// (and rarely the next one) and every other Chunk keeps its hash.
///
/// Normalized chunking: a stricter mask until the target size and a looser one
/// after it keeps sizes close to the target. All arithmetic is on `u64`, so
/// the result does not depend on the platform's pointer width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentDefinedChunker {
    min: u64,
    target: u64,
    max: u64,
    mask_strict: u64,
    mask_loose: u64,
}

impl ContentDefinedChunker {
    /// The target Chunk size of the spec, 64 KiB.
    pub const DEFAULT_TARGET: usize = 64 * 1024;
    /// The default minimum Chunk size (a quarter of the target).
    pub const DEFAULT_MIN: usize = 16 * 1024;
    /// The default maximum Chunk size (four times the target).
    pub const DEFAULT_MAX: usize = 256 * 1024;

    /// `target` is rounded up to a power of two (at least 4, at most 2^62); `min` is capped
    /// at `target` and `max` raised to at least `target`.
    pub fn new(min: usize, target: usize, max: usize) -> ContentDefinedChunker {
        let target = (target as u64).clamp(4, 1 << 62).next_power_of_two();
        let min = (min as u64).clamp(1, target);
        let max = (max as u64).max(target);
        let bits = target.trailing_zeros();
        // the high bits of the hash see the longest window of bytes
        let mask = |bits: u32| (u64::MAX >> (64 - bits)) << (64 - bits);
        ContentDefinedChunker {
            min,
            target,
            max,
            mask_strict: mask((bits + 2).min(63)),
            mask_loose: mask((bits - 2).max(1)),
        }
    }

    pub fn min_size(&self) -> usize {
        self.min as usize
    }

    pub fn target_size(&self) -> usize {
        self.target as usize
    }

    pub fn max_size(&self) -> usize {
        self.max as usize
    }

    /// The length of the Chunk that starts `data`.
    fn cut(&self, data: &[u8]) -> usize {
        let len = data.len() as u64;
        if len <= self.min {
            return data.len();
        }
        let limit = len.min(self.max);
        let normal = limit.min(self.target);
        let mut hash = 0u64;
        let mut i = self.min;
        while i < limit {
            hash = (hash << 1).wrapping_add(GEAR[usize::from(data[i as usize])]);
            i += 1;
            let mask = if i <= normal {
                self.mask_strict
            } else {
                self.mask_loose
            };
            if hash & mask == 0 {
                return i as usize;
            }
        }
        limit as usize
    }
}

impl Default for ContentDefinedChunker {
    fn default() -> Self {
        ContentDefinedChunker::new(Self::DEFAULT_MIN, Self::DEFAULT_TARGET, Self::DEFAULT_MAX)
    }
}

impl Chunker for ContentDefinedChunker {
    fn boundaries(&self, data: &[u8]) -> Vec<usize> {
        let mut ends = Vec::new();
        let mut start = 0;
        while start < data.len() {
            start += self.cut(&data[start..]);
            ends.push(start);
        }
        ends
    }
}

/// Why a Chunk store operation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkStoreError(pub String);

impl std::fmt::Display for ChunkStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "chunk store: {}", self.0)
    }
}

impl std::error::Error for ChunkStoreError {}

/// Where Chunks live, as compressed bytes under their hash. Writes are atomic
/// per Chunk. Implementations: in-memory (this module), directory and OPFS
/// (later tickets).
pub trait ChunkStore {
    fn has(&self, hash: &ChunkHash) -> Result<bool, ChunkStoreError>;
    /// The stored (compressed) bytes, as stored: not verified (the sync
    /// engine and assembly verify them against the Chunk list).
    fn get(&self, hash: &ChunkHash) -> Result<Option<Vec<u8>>, ChunkStoreError>;
    /// Stores compressed bytes under `hash`. Does not check them: the sync
    /// engine verifies before it puts, and assembly verifies again.
    fn put(&mut self, hash: ChunkHash, compressed: Vec<u8>) -> Result<(), ChunkStoreError>;
    fn delete(&mut self, hash: &ChunkHash) -> Result<(), ChunkStoreError>;
    fn list(&self) -> Result<Vec<ChunkHash>, ChunkStoreError>;
    /// The Chunks untouched for at least `idle` (by modification time). A
    /// store that several processes or tabs share must honour `idle`, as it
    /// is what keeps garbage collection from removing a Chunk another sync
    /// has just written; a store only one sync uses at a time may return
    /// every Chunk.
    fn list_idle(&self, idle: std::time::Duration) -> Result<Vec<ChunkHash>, ChunkStoreError>;
}

/// A Chunk store in memory, for tests and short-lived use.
#[derive(Debug, Default, Clone)]
pub struct MemoryChunkStore {
    chunks: BTreeMap<ChunkHash, Vec<u8>>,
}

impl MemoryChunkStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ChunkStore for MemoryChunkStore {
    fn has(&self, hash: &ChunkHash) -> Result<bool, ChunkStoreError> {
        Ok(self.chunks.contains_key(hash))
    }

    fn get(&self, hash: &ChunkHash) -> Result<Option<Vec<u8>>, ChunkStoreError> {
        Ok(self.chunks.get(hash).cloned())
    }

    fn put(&mut self, hash: ChunkHash, compressed: Vec<u8>) -> Result<(), ChunkStoreError> {
        self.chunks.insert(hash, compressed);
        Ok(())
    }

    fn delete(&mut self, hash: &ChunkHash) -> Result<(), ChunkStoreError> {
        self.chunks.remove(hash);
        Ok(())
    }

    fn list(&self) -> Result<Vec<ChunkHash>, ChunkStoreError> {
        Ok(self.chunks.keys().copied().collect())
    }

    /// Memory has no clock and no other sharer: every Chunk.
    fn list_idle(&self, _idle: std::time::Duration) -> Result<Vec<ChunkHash>, ChunkStoreError> {
        self.list()
    }
}

fn compress(bytes: &[u8]) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(bytes, ruzstd::encoding::CompressionLevel::Fastest)
}

/// Smallest window a Chunk's frame may declare.
const MIN_WINDOW_CAP: u64 = 1 << 20;

/// Decompresses a stored Chunk, refusing one that expands past `max_len`
/// bytes (the length its Chunk list states), so a hostile Chunk cannot
/// exhaust memory. Does not check the hash.
pub fn decompress_chunk(stored: &[u8], max_len: u64) -> Result<Vec<u8>, ChunkStoreError> {
    // the frame header names the window the decoder allocates: cap it, as a
    // hostile frame could ask for gigabytes
    let window = max_len.max(MIN_WINDOW_CAP);
    let decoder = ruzstd::decoding::StreamingDecoder::new_with_max_window_size(stored, window)
        .map_err(|e| ChunkStoreError(format!("bad zstd frame: {e}")))?;
    let mut out = Vec::new();
    decoder
        .take(max_len.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|e| ChunkStoreError(format!("bad zstd data: {e}")))?;
    if out.len() as u64 > max_len {
        return Err(ChunkStoreError("chunk is longer than listed".into()));
    }
    Ok(out)
}

/// The fields of an Export that a client reads before any Chunk. They head
/// the stream and are repeated in the Chunk list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportHeader {
    pub format_version: u32,
    pub index_version: u64,
    pub transform_id: Option<String>,
    /// Entries in the Export, which a loaded Synced index must match.
    pub entry_count: u64,
}

fn check_format_version(version: u32) -> Result<(), AssembleError> {
    if version == EXPORT_FORMAT_VERSION {
        Ok(())
    } else {
        Err(AssembleError::UnsupportedFormat { version })
    }
}

const EXPORT_MAGIC: &[u8; 4] = b"L64X";
/// Heads the Folded-name stream, which repeats the main stream's header.
const FOLDED_MAGIC: &[u8; 4] = b"L64F";
/// depth, kind, flags, name length (each at least one byte), size, mtime, btime.
const MIN_RECORD: usize = 4 + 3 * 8;
/// Stored in the btime field for Entries without a birth time.
const NO_BTIME: i64 = i64::MIN;

impl ExportHeader {
    fn write(&self, out: &mut Vec<u8>, magic: &[u8; 4]) {
        out.extend_from_slice(magic);
        out.extend_from_slice(&self.format_version.to_le_bytes());
        out.extend_from_slice(&self.index_version.to_le_bytes());
        let id = self.transform_id.as_deref().unwrap_or("").as_bytes();
        out.extend_from_slice(&(id.len() as u16).to_le_bytes());
        out.extend_from_slice(id);
        out.extend_from_slice(&self.entry_count.to_le_bytes());
    }

    fn read(r: &mut Reader, magic: &[u8; 4]) -> Result<ExportHeader, AssembleError> {
        if r.take(4)? != magic {
            return Err(AssembleError::BadExport("not an Export stream"));
        }
        let format_version = r.u32()?;
        check_format_version(format_version)?;
        let index_version = r.u64()?;
        let id_len = usize::from(r.u16()?);
        let id = std::str::from_utf8(r.take(id_len)?)
            .map_err(|_| AssembleError::BadExport("Transform ID is not UTF-8"))?;
        let entry_count = r.u64()?;
        Ok(ExportHeader {
            format_version,
            index_version,
            transform_id: (!id.is_empty()).then(|| id.to_string()),
            entry_count,
        })
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], AssembleError> {
        if self.0.len() < n {
            return Err(AssembleError::BadExport("truncated"));
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], AssembleError> {
        Ok(self.take(N)?.try_into().expect("take returns N bytes"))
    }

    fn u8(&mut self) -> Result<u8, AssembleError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, AssembleError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32, AssembleError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, AssembleError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn i64(&mut self) -> Result<i64, AssembleError> {
        Ok(i64::from_le_bytes(self.array()?))
    }

    /// An unsigned LEB128 number that fits in `u32`.
    fn varint(&mut self) -> Result<u32, AssembleError> {
        let mut value = 0u64;
        for shift in (0..35).step_by(7) {
            let byte = self.u8()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return u32::try_from(value)
                    .map_err(|_| AssembleError::BadExport("number too big"));
            }
        }
        Err(AssembleError::BadExport("number too long"))
    }
}

fn write_varint(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn kind_byte(kind: EntryKind) -> u8 {
    match kind {
        EntryKind::File => 0,
        EntryKind::Dir => 1,
        EntryKind::Link => 2,
    }
}

fn flags_byte(f: EntryFlags) -> u8 {
    u8::from(f.hidden)
        | u8::from(f.system) << 1
        | u8::from(f.readonly) << 2
        | u8::from(f.symlink) << 3
}

/// An Index as one Rule set may see it, serialized and not yet chunked.
#[derive(Clone, Debug)]
pub struct Export {
    header: ExportHeader,
    header_len: usize,
    main: Vec<u8>,
    folded: Option<Vec<u8>>,
}

impl Export {
    pub fn header(&self) -> &ExportHeader {
        &self.header
    }

    /// The main stream: its header, then the visible Entries in stable path
    /// order.
    pub fn main(&self) -> &[u8] {
        &self.main
    }

    /// The Folded-name stream: the same header, then one record per Entry of
    /// the main stream, in the same order. `None` for a Database without a
    /// Transform.
    pub fn folded(&self) -> Option<&[u8]> {
        self.folded.as_deref()
    }

    /// Bytes of the stream taken by its header; the Entry records follow.
    #[doc(hidden)]
    pub fn header_len(&self) -> usize {
        self.header_len
    }

    /// Cuts both streams with the default [`ContentDefinedChunker`]; see
    /// [`Export::chunk_into`].
    pub fn chunk(&self, store: &mut dyn ChunkStore) -> Result<ChunkList, ChunkStoreError> {
        self.chunk_into(&ContentDefinedChunker::default(), store)
    }

    /// Cuts the main stream, and the Folded-name stream if there is one, with
    /// `chunker`, puts each Chunk (compressed) into `store` unless it is
    /// already there, and returns the Chunk list.
    pub fn chunk_into(
        &self,
        chunker: &dyn Chunker,
        store: &mut dyn ChunkStore,
    ) -> Result<ChunkList, ChunkStoreError> {
        let main = chunk_stream(&self.main, chunker, store)?;
        let folded = match &self.folded {
            Some(bytes) => Some(chunk_stream(bytes, chunker, store)?),
            None => None,
        };
        Ok(ChunkList {
            header: self.header.clone(),
            main,
            folded,
        })
    }
}

fn chunk_stream(
    bytes: &[u8],
    chunker: &dyn Chunker,
    store: &mut dyn ChunkStore,
) -> Result<Vec<ChunkRef>, ChunkStoreError> {
    let mut refs = Vec::new();
    let mut start = 0;
    for end in chunker.boundaries(bytes) {
        let piece = &bytes[start..end];
        start = end;
        let hash = ChunkHash::of(piece);
        let compressed_len = match store.get(&hash)? {
            Some(existing) => existing.len(),
            None => {
                let c = compress(piece);
                let len = c.len();
                store.put(hash, c)?;
                len
            }
        };
        refs.push(ChunkRef {
            hash,
            len: piece.len() as u64,
            compressed_len: compressed_len as u64,
        });
    }
    Ok(refs)
}

impl Index {
    /// The Export this Rule set may see. Hidden Entries, and ancestors above
    /// an allowed subtree, are not in it; Folder size is not either. The
    /// Folded names of the Entries it holds are a second stream.
    ///
    /// Each record is: depth (LEB128), kind, flags, name length (LEB128), size,
    /// mtime and btime (8 bytes little-endian each), then the name. The name
    /// is the last path segment, or the whole path for a root. Nothing in a
    /// record depends on another Entry's position.
    ///
    /// The Folded-name stream (only with a Transform) has the same header with
    /// the magic `L64F`, then per Entry, in the same order, a LEB128 number: 0
    /// when the Folded name equals the name, else the Folded name's length plus
    /// one, followed by its bytes.
    pub fn export(&self, rules: &RuleSet) -> Result<Export, BuildError> {
        let mut body = Vec::new();
        let mut count = 0u64;
        // paths of the ancestors of the next Entry, root first
        let mut open: Vec<String> = Vec::new();
        let mut folded_body = self.transform_id().map(|_| Vec::new());
        for (position, entry) in self.visible_positions(rules) {
            let path = entry.published_path;
            while open.last().is_some_and(|top| !is_ancestor(top, &path)) {
                open.pop();
            }
            if let Some(top) = open.last()
                && parent_path(&path) != Some(top.as_str())
            {
                return Err(BuildError::MissingParent {
                    published_path: path,
                });
            }
            let name = if open.is_empty() {
                &path
            } else {
                last_segment(&path)
            };
            if let Some(folded) = &mut folded_body {
                match self.folded_stored_if_differs(position) {
                    None => write_varint(folded, 0),
                    Some(text) => {
                        write_varint(folded, text.len() as u32 + 1);
                        folded.extend_from_slice(text.as_bytes());
                    }
                }
            }
            write_varint(&mut body, open.len() as u32);
            body.push(kind_byte(entry.kind));
            body.push(flags_byte(entry.flags));
            write_varint(&mut body, name.len() as u32);
            body.extend_from_slice(&entry.size.to_le_bytes());
            body.extend_from_slice(&entry.mtime.to_le_bytes());
            body.extend_from_slice(&entry.btime.unwrap_or(NO_BTIME).to_le_bytes());
            body.extend_from_slice(name.as_bytes());
            count += 1;
            open.push(path);
        }
        let header = ExportHeader {
            format_version: EXPORT_FORMAT_VERSION,
            index_version: self.version(),
            transform_id: self.transform_id().map(str::to_string),
            entry_count: count,
        };
        let mut main = Vec::new();
        header.write(&mut main, EXPORT_MAGIC);
        let header_len = main.len();
        main.extend_from_slice(&body);
        let folded = folded_body.map(|body| {
            let mut stream = Vec::new();
            header.write(&mut stream, FOLDED_MAGIC);
            stream.extend_from_slice(&body);
            stream
        });
        Ok(Export {
            header,
            header_len,
            main,
            folded,
        })
    }
}

/// One Chunk of a Chunk list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkRef {
    pub hash: ChunkHash,
    pub len: u64,
    pub compressed_len: u64,
}

impl ChunkRef {
    /// The uncompressed bytes of a stored Chunk, if they have the listed
    /// length and hash.
    pub fn open(&self, stored: &[u8]) -> Option<Vec<u8>> {
        let plain = decompress_chunk(stored, self.len).ok()?;
        (plain.len() as u64 == self.len && ChunkHash::of(&plain) == self.hash).then_some(plain)
    }
}

/// The ordered Chunks that make up one Export at one Index version: those of
/// the main stream and, for a Database with a Transform, those of the
/// Folded-name stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChunkList {
    header: ExportHeader,
    main: Vec<ChunkRef>,
    folded: Option<Vec<ChunkRef>>,
}

impl ChunkList {
    /// A list of the main stream alone.
    pub fn new(header: ExportHeader, main: Vec<ChunkRef>) -> ChunkList {
        ChunkList {
            header,
            main,
            folded: None,
        }
    }

    /// The same list with the Chunks of the Folded-name stream.
    pub fn with_folded(mut self, folded: Vec<ChunkRef>) -> ChunkList {
        self.folded = Some(folded);
        self
    }

    /// The Chunks of the Folded-name stream, in order; `None` when the
    /// Database has no Transform.
    pub fn folded(&self) -> Option<&[ChunkRef]> {
        self.folded.as_deref()
    }

    /// What the main stream alone costs to download (compressed lengths).
    pub fn main_size(&self) -> u64 {
        self.main.iter().map(|c| c.compressed_len).sum()
    }

    /// What the Folded-name stream costs to download; 0 without one.
    pub fn folded_size(&self) -> u64 {
        self.folded.iter().flatten().map(|c| c.compressed_len).sum()
    }

    pub fn header(&self) -> &ExportHeader {
        &self.header
    }

    /// The Chunks of the main stream, in order.
    pub fn main(&self) -> &[ChunkRef] {
        &self.main
    }

    /// What downloading the whole Export costs: the sum of the Chunks'
    /// compressed lengths of both streams (the bytes a client fetches), not
    /// the uncompressed streams. The compressed length is of the stored zstd frame, which the
    /// pure-Rust encoder produces identically on every platform.
    pub fn export_size(&self) -> u64 {
        self.main_size() + self.folded_size()
    }

    /// The list as the Server sends it (`GET /api/v1/databases/{db}/export`):
    /// the header fields, each stream's Chunks as `{hash, len,
    /// compressed_len}` (`folded` is `null` without a Transform) and the
    /// sizes a client shows before it downloads.
    pub fn to_json(&self) -> serde_json::Value {
        let refs = |chunks: &[ChunkRef]| {
            chunks
                .iter()
                .map(|c| {
                    serde_json::json!({
                        "hash": c.hash.to_hex(),
                        "len": c.len,
                        "compressed_len": c.compressed_len,
                    })
                })
                .collect::<Vec<_>>()
        };
        serde_json::json!({
            "format_version": self.header.format_version,
            "index_version": self.header.index_version,
            "transform_id": self.header.transform_id,
            "entry_count": self.header.entry_count,
            "main": refs(&self.main),
            "folded": self.folded.as_deref().map(refs),
            "main_size": self.main_size(),
            "folded_size": self.folded_size(),
            "export_size": self.export_size(),
        })
    }

    /// Reads [`ChunkList::to_json`]; `None` when a field is missing or
    /// malformed. The sizes are recomputed, never trusted. The format version
    /// is not checked here: [`ChunkList::check_supported`] does that.
    pub fn from_json(value: &serde_json::Value) -> Option<ChunkList> {
        fn refs(value: &serde_json::Value) -> Option<Vec<ChunkRef>> {
            value
                .as_array()?
                .iter()
                .map(|c| {
                    Some(ChunkRef {
                        hash: ChunkHash::from_hex(c.get("hash")?.as_str()?)?,
                        len: c.get("len")?.as_u64()?,
                        compressed_len: c.get("compressed_len")?.as_u64()?,
                    })
                })
                .collect()
        }
        let transform_id = match value.get("transform_id")? {
            serde_json::Value::Null => None,
            t => Some(t.as_str()?.to_string()),
        };
        let header = ExportHeader {
            format_version: u32::try_from(value.get("format_version")?.as_u64()?).ok()?,
            index_version: value.get("index_version")?.as_u64()?,
            transform_id,
            entry_count: value.get("entry_count")?.as_u64()?,
        };
        let list = ChunkList::new(header, refs(value.get("main")?)?);
        match value.get("folded") {
            None | Some(serde_json::Value::Null) => Some(list),
            Some(f) => Some(list.with_folded(refs(f)?)),
        }
    }

    /// Whether this build reads the Export format the list announces. A client
    /// checks this before it fetches any Chunk.
    pub fn check_supported(&self) -> Result<(), AssembleError> {
        check_format_version(self.header.format_version)
    }
}

/// Why a Synced index could not be assembled.
#[derive(Debug)]
pub enum AssembleError {
    /// The Export format is not one this build reads.
    UnsupportedFormat {
        version: u32,
    },
    /// A Chunk of the list is not in the store.
    MissingChunk(ChunkHash),
    /// A Chunk's bytes do not decompress to its hash and length.
    CorruptChunk(ChunkHash),
    Store(ChunkStoreError),
    /// The stream is not a well-formed Export.
    BadExport(&'static str),
    /// The Export cannot become an Index (for example an unknown Transform).
    Build(BuildError),
    Load(LoadError),
    /// The stream's header differs from the Chunk list's.
    HeaderMismatch,
}

impl std::fmt::Display for AssembleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AssembleError::UnsupportedFormat { version } => {
                write!(f, "unsupported Export format version {version}")
            }
            AssembleError::MissingChunk(h) => write!(f, "chunk {h} is missing"),
            AssembleError::CorruptChunk(h) => write!(f, "chunk {h} is corrupt"),
            AssembleError::Store(e) => e.fmt(f),
            AssembleError::BadExport(why) => write!(f, "malformed Export: {why}"),
            AssembleError::Build(e) => write!(f, "cannot build the Index: {e}"),
            AssembleError::Load(e) => write!(f, "cannot load the Export: {e}"),
            AssembleError::HeaderMismatch => write!(f, "the Export does not match its header"),
        }
    }
}

impl std::error::Error for AssembleError {}

/// A Server's normal URL and a Database on it: the identity of a Synced
/// index as a Source.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SyncedSource {
    server: String,
    database: String,
}

impl SyncedSource {
    pub fn new(server_url: &str, database: &str) -> SyncedSource {
        SyncedSource {
            server: normal_url(server_url),
            database: database.to_string(),
        }
    }

    /// The Server's URL in its normal form.
    pub fn server(&self) -> &str {
        &self.server
    }

    pub fn database(&self) -> &str {
        &self.database
    }

    /// The id the search window and `source:` use.
    pub fn id(&self) -> SourceId {
        server_source_id(&self.server, &self.database)
    }
}

/// A client's copy of an Export, loaded as a Source: searched exactly like a
/// local Database Index. Its Hits carry the plain Database name, so `db:`
/// selects it as it selects the Server Database; `source:` carries the
/// Source identity.
pub struct SyncedIndex {
    source: SyncedSource,
    header: ExportHeader,
    index: Arc<Index>,
    folded_names_not_synced: bool,
}

/// Whether a Synced index takes the Folded-name stream of its Export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoldedNames {
    Include,
    Skip,
}

impl From<bool> for FoldedNames {
    /// `true` is [`FoldedNames::Include`].
    fn from(include: bool) -> FoldedNames {
        if include {
            FoldedNames::Include
        } else {
            FoldedNames::Skip
        }
    }
}

/// The decompressed, verified bytes of the Chunks `refs`, in order.
fn read_stream(refs: &[ChunkRef], store: &dyn ChunkStore) -> Result<Vec<u8>, AssembleError> {
    let mut total = 0usize;
    for chunk in refs {
        total = usize::try_from(chunk.len)
            .ok()
            .and_then(|n| total.checked_add(n))
            .ok_or(AssembleError::CorruptChunk(chunk.hash))?;
    }
    let mut bytes = Vec::new();
    // the sum is only the list's claim: reserve it only if the allocator agrees
    bytes
        .try_reserve(total)
        .map_err(|_| AssembleError::BadExport("too big"))?;
    for chunk in refs {
        let stored = store
            .get(&chunk.hash)
            .map_err(AssembleError::Store)?
            .ok_or(AssembleError::MissingChunk(chunk.hash))?;
        let plain = chunk
            .open(&stored)
            .ok_or(AssembleError::CorruptChunk(chunk.hash))?;
        bytes.extend_from_slice(&plain);
    }
    Ok(bytes)
}

impl SyncedIndex {
    /// [`SyncedIndex::assemble_with`] with [`FoldedNames::Include`].
    pub fn assemble(
        source: SyncedSource,
        list: &ChunkList,
        store: &dyn ChunkStore,
    ) -> Result<SyncedIndex, AssembleError> {
        SyncedIndex::assemble_with(source, list, store, FoldedNames::Include)
    }

    /// Rebuilds the streams from `store`, verifying every Chunk's length and
    /// hash, reads them and loads them through the Index reader (which derives
    /// Folder size and Entry counts from what it received).
    ///
    /// With [`FoldedNames::Skip`] the Folded-name stream is not read (its
    /// Chunks need not be in `store`): the Index has no Folded-name column, so
    /// Queries on it behave as `fold:off` and need no Transform, and
    /// [`SyncedIndex::folded_names_not_synced`] is set. With
    /// [`FoldedNames::Include`], a Database with a Transform must have the stream in the list, and the
    /// stream must match the main stream (version, Transform ID, Entry count).
    pub fn assemble_with(
        source: SyncedSource,
        list: &ChunkList,
        store: &dyn ChunkStore,
        folded_names: FoldedNames,
    ) -> Result<SyncedIndex, AssembleError> {
        let bytes = SyncedIndex::index_file_bytes(list, store, folded_names)?;
        let index = Index::load(bytes).map_err(AssembleError::Load)?;
        SyncedIndex::from_index(source, &list.header, index, folded_names)
    }

    /// The bytes of the Index file [`SyncedIndex::assemble_with`] loads, for a
    /// client that keeps the assembled Index as a file and opens it with
    /// [`Index::open`] (then [`SyncedIndex::from_index`]). The checks are those
    /// of [`SyncedIndex::assemble_with`].
    pub fn index_file_bytes(
        list: &ChunkList,
        store: &dyn ChunkStore,
        folded_names: FoldedNames,
    ) -> Result<Vec<u8>, AssembleError> {
        list.check_supported()?;
        let include_folded_names = folded_names == FoldedNames::Include;
        let has_transform = list.header.transform_id.is_some();
        if list.folded.is_some() && !has_transform {
            return Err(AssembleError::BadExport("Folded names without a Transform"));
        }
        if include_folded_names && has_transform && list.folded.is_none() {
            return Err(AssembleError::BadExport("Folded names missing"));
        }
        let bytes = read_stream(&list.main, store)?;
        let folded = match (&list.folded, include_folded_names) {
            (Some(refs), true) => Some(read_stream(refs, store)?),
            _ => None,
        };
        export_index_bytes(&bytes, folded.as_deref(), &list.header)
    }

    /// A Synced index of `source` from an `index` that was assembled (or
    /// opened from a file written) with [`SyncedIndex::index_file_bytes`] for
    /// a Chunk list with `header`. An Index of another version or size, or
    /// with a Folded-name column that `folded_names` does not call for, is
    /// refused.
    pub fn from_index(
        source: SyncedSource,
        header: &ExportHeader,
        index: Index,
        folded_names: FoldedNames,
    ) -> Result<SyncedIndex, AssembleError> {
        if index.version() != header.index_version || index.len() as u64 != header.entry_count {
            return Err(AssembleError::HeaderMismatch);
        }
        // the Folded-name column is there exactly when it was asked for
        let has_folded = header.transform_id.is_some() && folded_names == FoldedNames::Include;
        if index.has_folded_names() != has_folded {
            return Err(AssembleError::HeaderMismatch);
        }
        let index = index
            .with_database(source.database())
            .with_source(source.id());
        Ok(SyncedIndex {
            source,
            header: header.clone(),
            index: Arc::new(index),
            folded_names_not_synced: header.transform_id.is_some()
                && folded_names == FoldedNames::Skip,
        })
    }

    /// Whether the Database has a Transform but its Folded names were left
    /// out, so Queries on this Synced index behave as `fold:off`. The search
    /// window shows it as a hint on the Source.
    pub fn folded_names_not_synced(&self) -> bool {
        self.folded_names_not_synced
    }

    pub fn source(&self) -> &SyncedSource {
        &self.source
    }

    pub fn header(&self) -> &ExportHeader {
        &self.header
    }

    pub fn index(&self) -> &Index {
        &self.index
    }

    /// The loaded Index, shared so a [`crate::Databases`] can hold it too.
    pub fn shared_index(&self) -> Arc<Index> {
        Arc::clone(&self.index)
    }
}

/// Reads an Export stream into an in-memory Index. The stream's header, and
/// the Folded-name stream's if given, must equal the Chunk list's. Without a
/// Folded-name stream the Index has no Folded-name column.
#[cfg(test)]
fn read_export(
    bytes: &[u8],
    folded: Option<&[u8]>,
    expected: &ExportHeader,
) -> Result<Index, AssembleError> {
    Index::load(export_index_bytes(bytes, folded, expected)?).map_err(AssembleError::Load)
}

/// The bytes of the Index file an Export stream (and its Folded-name stream,
/// if given) makes. See [`read_export`].
fn export_index_bytes(
    bytes: &[u8],
    folded: Option<&[u8]>,
    expected: &ExportHeader,
) -> Result<Vec<u8>, AssembleError> {
    let mut r = Reader(bytes);
    let header = ExportHeader::read(&mut r, EXPORT_MAGIC)?;
    if header != *expected {
        return Err(AssembleError::HeaderMismatch);
    }
    let mut folded = match folded {
        Some(stream) => {
            let mut fr = Reader(stream);
            if ExportHeader::read(&mut fr, FOLDED_MAGIC)? != *expected {
                return Err(AssembleError::HeaderMismatch);
            }
            // one byte per Entry at least
            if header.entry_count > fr.0.len() as u64 {
                return Err(AssembleError::BadExport("more Entries than Folded names"));
            }
            Some(fr)
        }
        None => None,
    };
    // a count the bytes cannot hold is refused before anything is reserved
    if header.entry_count > (r.0.len() / MIN_RECORD) as u64 {
        return Err(AssembleError::BadExport("more Entries than bytes"));
    }
    let mut builder = IndexBuilder::new().version(header.index_version);
    if folded.is_some()
        && let Some(id) = &header.transform_id
    {
        builder = builder.transform_id(id.clone());
    }
    // path of the latest Entry at each depth
    let mut open: Vec<String> = Vec::new();
    for _ in 0..header.entry_count {
        let depth = r.varint()? as usize;
        let kind = match r.u8()? {
            0 => EntryKind::File,
            1 => EntryKind::Dir,
            2 => EntryKind::Link,
            _ => return Err(AssembleError::BadExport("unknown kind")),
        };
        let flags = r.u8()?;
        if flags & !0b1111 != 0 {
            return Err(AssembleError::BadExport("unknown flags"));
        }
        let name_len = r.varint()? as usize;
        let (size, mtime, btime) = (r.u64()?, r.i64()?, r.i64()?);
        let name = std::str::from_utf8(r.take(name_len)?)
            .map_err(|_| AssembleError::BadExport("name is not UTF-8"))?;
        if depth > 0 && (name.is_empty() || name == "." || name == ".." || name.contains('/')) {
            return Err(AssembleError::BadExport("invalid name"));
        }
        if depth > open.len() {
            return Err(AssembleError::BadExport("Entry without a parent"));
        }
        open.truncate(depth);
        let path = match open.last() {
            None => name.to_string(),
            Some(parent) if parent == "/" => format!("/{name}"),
            Some(parent) => format!("{parent}/{name}"),
        };
        let folded_name = match &mut folded {
            Some(fr) => match fr.varint()? {
                0 => None,
                n => Some(
                    std::str::from_utf8(fr.take(n as usize - 1)?)
                        .map_err(|_| AssembleError::BadExport("Folded name is not UTF-8"))?
                        .to_string(),
                ),
            },
            None => None,
        };
        let entry = Entry {
            published_path: path.clone(),
            kind,
            size,
            mtime,
            btime: (btime != NO_BTIME).then_some(btime),
            flags: EntryFlags {
                hidden: flags & 1 != 0,
                system: flags & 2 != 0,
                readonly: flags & 4 != 0,
                symlink: flags & 8 != 0,
            },
        };
        if folded.is_some() {
            builder.add_with_folded(entry, folded_name);
        } else {
            builder.add(entry);
        }
        open.push(path);
    }
    if !r.0.is_empty() || folded.is_some_and(|fr| !fr.0.is_empty()) {
        return Err(AssembleError::BadExport("trailing bytes"));
    }
    builder.build().map_err(AssembleError::Build)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(depth: u8, name: &str) -> Vec<u8> {
        let mut r = vec![depth, 1, 0, name.len() as u8];
        r.extend_from_slice(&[0; 24]);
        r.extend_from_slice(name.as_bytes());
        r
    }

    fn stream(records: &[Vec<u8>]) -> (Vec<u8>, ExportHeader) {
        let header = ExportHeader {
            format_version: EXPORT_FORMAT_VERSION,
            index_version: 1,
            transform_id: None,
            entry_count: records.len() as u64,
        };
        let mut bytes = Vec::new();
        header.write(&mut bytes, EXPORT_MAGIC);
        records.iter().for_each(|r| bytes.extend_from_slice(r));
        (bytes, header)
    }

    #[test]
    fn a_name_that_could_climb_out_of_its_parent_is_refused() {
        for bad in ["", ".", "..", "a/b", "/"] {
            let (bytes, header) = stream(&[record(0, "/r"), record(1, bad)]);
            assert!(
                matches!(
                    read_export(&bytes, None, &header),
                    Err(AssembleError::BadExport(_))
                ),
                "{bad:?}"
            );
        }
        let (bytes, header) = stream(&[record(0, "/r"), record(1, "ok"), record(2, "..x")]);
        let index = read_export(&bytes, None, &header).unwrap();
        assert!(index.find("/r/ok/..x").is_some());
    }

    fn tiny_export() -> Export {
        let mut b = IndexBuilder::new().transform_id("und-t-und-latn-d0-ascii");
        for (path, kind) in [
            ("/r", EntryKind::Dir),
            ("/r/Caf\u{e9}", EntryKind::File),
            ("/r/b", EntryKind::File),
        ] {
            b.add(Entry {
                published_path: path.into(),
                kind,
                size: 1,
                mtime: 1,
                btime: None,
                flags: EntryFlags::default(),
            });
        }
        Index::load(b.build().unwrap())
            .unwrap()
            .export(&RuleSet::new().allow("/").unwrap())
            .unwrap()
    }

    #[cfg(feature = "native")]
    fn folded_stream_of(header: &ExportHeader, names: &[Option<&str>]) -> Vec<u8> {
        let mut out = Vec::new();
        header.write(&mut out, FOLDED_MAGIC);
        for n in names {
            match n {
                None => out.push(0),
                Some(text) => {
                    out.push(text.len() as u8 + 1);
                    out.extend_from_slice(text.as_bytes());
                }
            }
        }
        out
    }

    #[cfg(feature = "native")]
    fn with_transform(records: &[Vec<u8>]) -> (Vec<u8>, ExportHeader) {
        let (_, mut header) = stream(records);
        header.transform_id = Some("und-t-und-latn-d0-ascii".into());
        let mut bytes = Vec::new();
        header.write(&mut bytes, EXPORT_MAGIC);
        records.iter().for_each(|r| bytes.extend_from_slice(r));
        (bytes, header)
    }

    #[test]
    #[cfg(feature = "native")] // `Index::search` is native-only
    fn received_folded_names_are_used_as_given_not_recomputed() {
        let (main, header) = with_transform(&[record(0, "/r"), record(1, "plain.txt")]);
        let folded = folded_stream_of(&header, &[None, Some("zzz")]);
        let index = read_export(&main, Some(&folded), &header).unwrap();
        let hits = index.search(&crate::Query::parse("zzz").unwrap());
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].published_path(), "/r/plain.txt");
        assert!(hits[0].matched_only_via_folded_name());
    }

    #[test]
    #[cfg(feature = "native")] // `Index::search` is native-only
    fn supplied_folded_names_stay_with_their_entry_when_the_builder_drops_a_collision() {
        // the NFC and NFD spellings of one path: the first added is kept
        let (main, header) = with_transform(&[
            record(0, "/r"),
            record(1, "\u{e9}.txt"),
            record(1, "e\u{301}.txt"),
        ]);
        let folded = folded_stream_of(&header, &[None, Some("aaa"), Some("bbb")]);
        let index = read_export(&main, Some(&folded), &header).unwrap();
        let found = |q: &str| index.search(&crate::Query::parse(q).unwrap()).len();
        assert_eq!((found("aaa"), found("bbb")), (1, 0));
    }

    #[test]
    fn a_malformed_folded_stream_is_refused() {
        let export = tiny_export();
        let (main, folded) = (export.main(), export.folded().unwrap().to_vec());
        let header = export.header().clone();
        assert!(read_export(main, Some(&folded), &header).is_ok());
        let refused = |stream: &[u8]| {
            assert!(
                matches!(
                    read_export(main, Some(stream), &header),
                    Err(AssembleError::BadExport(_) | AssembleError::HeaderMismatch)
                ),
                "{stream:?}"
            )
        };
        // cut off before the last Entry's record, and inside the last records
        refused(&folded[..folded.len() - 1]);
        refused(&folded[..folded.len() - 5]);
        // trailing bytes
        refused(&[folded.clone(), vec![0]].concat());
        // a Folded name that is not UTF-8
        refused(&[folded[..folded.len() - 1].to_vec(), vec![2, 0xff]].concat());
        // the wrong magic
        let mut bad = folded.clone();
        bad[..4].copy_from_slice(EXPORT_MAGIC);
        refused(&bad);
        // a length far beyond the bytes
        let hl = export.header_len();
        refused(&[folded[..hl].to_vec(), vec![0xff, 0xff, 0xff, 0xff, 0x0f]].concat());
        // an Entry count the stream cannot hold
        let mut big = header.clone();
        big.entry_count = 1 << 40;
        assert!(read_export(main, Some(&folded), &big).is_err());
    }

    #[test]
    fn a_frame_declaring_a_huge_window_is_refused() {
        // zstd magic, frame header (window descriptor only), one empty last raw block
        for window_descriptor in [0x60u8, 0xF8] {
            let frame = [
                0x28,
                0xB5,
                0x2F,
                0xFD,
                0x00,
                window_descriptor,
                0x01,
                0x00,
                0x00,
            ];
            assert!(
                decompress_chunk(&frame, 100).is_err(),
                "{window_descriptor:#x}"
            );
        }
        let ok = compress(b"hello");
        assert_eq!(decompress_chunk(&ok, 5).unwrap(), b"hello");
    }
}
