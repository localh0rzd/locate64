//! Exports, Chunks and the Synced index (ADR-0004, ADR-0007, ADR-0010).
//!
//! An Export is the Index a Rule set may see, serialized in its own format,
//! independent of the local Index format: Entries in stable path order, each
//! record holding its depth (the parent is the nearest preceding Entry one
//! level up) and its name's own length, so inserting an Entry changes only its
//! own record. Neither Folder size nor Folded names are stored; a reader
//! derives both. The stream is cut into Chunks by a [`Chunker`], each Chunk addressed by the
//! BLAKE3 hash of its uncompressed bytes and stored zstd-compressed in a
//! [`ChunkStore`]. A [`ChunkList`] names the Chunks of one Export, and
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
    /// The stored (compressed) bytes.
    fn get(&self, hash: &ChunkHash) -> Result<Option<Vec<u8>>, ChunkStoreError>;
    /// Stores compressed bytes under `hash`. Does not check them: the sync
    /// engine verifies before it puts, and assembly verifies again.
    fn put(&mut self, hash: ChunkHash, compressed: Vec<u8>) -> Result<(), ChunkStoreError>;
    fn delete(&mut self, hash: &ChunkHash) -> Result<(), ChunkStoreError>;
    fn list(&self) -> Result<Vec<ChunkHash>, ChunkStoreError>;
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
/// depth, kind, flags, name length (each at least one byte), size, mtime, btime.
const MIN_RECORD: usize = 4 + 3 * 8;
/// Stored in the btime field for Entries without a birth time.
const NO_BTIME: i64 = i64::MIN;

impl ExportHeader {
    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(EXPORT_MAGIC);
        out.extend_from_slice(&self.format_version.to_le_bytes());
        out.extend_from_slice(&self.index_version.to_le_bytes());
        let id = self.transform_id.as_deref().unwrap_or("").as_bytes();
        out.extend_from_slice(&(id.len() as u16).to_le_bytes());
        out.extend_from_slice(id);
        out.extend_from_slice(&self.entry_count.to_le_bytes());
    }

    fn read(r: &mut Reader) -> Result<ExportHeader, AssembleError> {
        if r.take(4)? != EXPORT_MAGIC {
            return Err(AssembleError::BadExport("not an Export"));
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

    /// Bytes of the stream taken by its header; the Entry records follow.
    #[doc(hidden)]
    pub fn header_len(&self) -> usize {
        self.header_len
    }

    /// Cuts the main stream with the default [`ContentDefinedChunker`]; see
    /// [`Export::chunk_into`].
    pub fn chunk(&self, store: &mut dyn ChunkStore) -> Result<ChunkList, ChunkStoreError> {
        self.chunk_into(&ContentDefinedChunker::default(), store)
    }

    /// Cuts the main stream with `chunker`, puts each Chunk (compressed) into
    /// `store` unless it is already there, and returns the Chunk list.
    pub fn chunk_into(
        &self,
        chunker: &dyn Chunker,
        store: &mut dyn ChunkStore,
    ) -> Result<ChunkList, ChunkStoreError> {
        let mut refs = Vec::new();
        let mut start = 0;
        for end in chunker.boundaries(&self.main) {
            let bytes = &self.main[start..end];
            start = end;
            let hash = ChunkHash::of(bytes);
            let compressed_len = match store.get(&hash)? {
                Some(existing) => existing.len(),
                None => {
                    let c = compress(bytes);
                    let len = c.len();
                    store.put(hash, c)?;
                    len
                }
            };
            refs.push(ChunkRef {
                hash,
                len: bytes.len() as u64,
                compressed_len: compressed_len as u64,
            });
        }
        Ok(ChunkList {
            header: self.header.clone(),
            main: refs,
        })
    }
}

impl Index {
    /// The Export this Rule set may see. Hidden Entries, and ancestors above
    /// an allowed subtree, are not in it; Folder size and Folded names are not
    /// either.
    ///
    /// Each record is: depth (LEB128), kind, flags, name length (LEB128), size,
    /// mtime and btime (8 bytes little-endian each), then the name. The name
    /// is the last path segment, or the whole path for a root. Nothing in a
    /// record depends on another Entry's position.
    pub fn export(&self, rules: &RuleSet) -> Result<Export, BuildError> {
        let mut body = Vec::new();
        let mut count = 0u64;
        // paths of the ancestors of the next Entry, root first
        let mut open: Vec<String> = Vec::new();
        for entry in self.visible_entries(rules) {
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
        header.write(&mut main);
        let header_len = main.len();
        main.extend_from_slice(&body);
        Ok(Export {
            header,
            header_len,
            main,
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

/// The ordered Chunks that make up one Export at one Index version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChunkList {
    header: ExportHeader,
    main: Vec<ChunkRef>,
}

impl ChunkList {
    pub fn new(header: ExportHeader, main: Vec<ChunkRef>) -> ChunkList {
        ChunkList { header, main }
    }

    pub fn header(&self) -> &ExportHeader {
        &self.header
    }

    /// The Chunks of the main stream, in order.
    pub fn main(&self) -> &[ChunkRef] {
        &self.main
    }

    /// What downloading the whole Export costs: the sum of the Chunks'
    /// compressed lengths (the bytes a client fetches), not the uncompressed
    /// stream. The compressed length is of the stored zstd frame, which the
    /// pure-Rust encoder produces identically on every platform.
    pub fn export_size(&self) -> u64 {
        self.main.iter().map(|c| c.compressed_len).sum()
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
}

impl SyncedIndex {
    /// Rebuilds the main stream from `store`, verifying every Chunk's length
    /// and hash, reads it and loads it through the Index reader (which derives
    /// Folder size, Entry counts and Folded names from what it received).
    pub fn assemble(
        source: SyncedSource,
        list: &ChunkList,
        store: &dyn ChunkStore,
    ) -> Result<SyncedIndex, AssembleError> {
        list.check_supported()?;
        let mut total = 0usize;
        for chunk in &list.main {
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
        for chunk in &list.main {
            let stored = store
                .get(&chunk.hash)
                .map_err(AssembleError::Store)?
                .ok_or(AssembleError::MissingChunk(chunk.hash))?;
            let plain = decompress_chunk(&stored, chunk.len)
                .map_err(|_| AssembleError::CorruptChunk(chunk.hash))?;
            if plain.len() as u64 != chunk.len || ChunkHash::of(&plain) != chunk.hash {
                return Err(AssembleError::CorruptChunk(chunk.hash));
            }
            bytes.extend_from_slice(&plain);
        }
        let index = read_export(&bytes, &list.header)?
            .with_database(source.database())
            .with_source(source.id());
        Ok(SyncedIndex {
            source,
            header: list.header.clone(),
            index: Arc::new(index),
        })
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

/// Reads an Export stream into an in-memory Index. The stream's header must
/// equal the Chunk list's.
fn read_export(bytes: &[u8], expected: &ExportHeader) -> Result<Index, AssembleError> {
    let mut r = Reader(bytes);
    let header = ExportHeader::read(&mut r)?;
    if header != *expected {
        return Err(AssembleError::HeaderMismatch);
    }
    // a count the bytes cannot hold is refused before anything is reserved
    if header.entry_count > (r.0.len() / MIN_RECORD) as u64 {
        return Err(AssembleError::BadExport("more Entries than bytes"));
    }
    let mut builder = IndexBuilder::new().version(header.index_version);
    if let Some(id) = &header.transform_id {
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
        builder.add(Entry {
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
        });
        open.push(path);
    }
    if !r.0.is_empty() {
        return Err(AssembleError::BadExport("trailing bytes"));
    }
    let bytes = builder.build().map_err(AssembleError::Build)?;
    Index::load(bytes).map_err(AssembleError::Load)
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
        header.write(&mut bytes);
        records.iter().for_each(|r| bytes.extend_from_slice(r));
        (bytes, header)
    }

    #[test]
    fn a_name_that_could_climb_out_of_its_parent_is_refused() {
        for bad in ["", ".", "..", "a/b", "/"] {
            let (bytes, header) = stream(&[record(0, "/r"), record(1, bad)]);
            assert!(
                matches!(
                    read_export(&bytes, &header),
                    Err(AssembleError::BadExport(_))
                ),
                "{bad:?}"
            );
        }
        let (bytes, header) = stream(&[record(0, "/r"), record(1, "ok"), record(2, "..x")]);
        let index = read_export(&bytes, &header).unwrap();
        assert!(index.find("/r/ok/..x").is_some());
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
