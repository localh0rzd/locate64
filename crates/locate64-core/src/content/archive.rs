//! Archive listings without extracting: names, sizes, dates, directory flags.
use super::SNIFF_BYTES;
use std::cell::Cell;
use std::io::{self, Read, Seek, SeekFrom};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Bounds on one listing. The caller sets them; nothing here is unbounded.
#[derive(Clone, Debug)]
pub struct ArchiveLimits {
    /// Entries returned; the rest are only counted.
    pub max_entries: usize,
    /// Bytes read (decompressed bytes for compressed tar) in total.
    pub max_bytes: u64,
    /// Wall-clock time for the whole listing.
    pub time_limit: Duration,
    /// Decoder memory in KiB (the xz dictionary, for one).
    pub max_memory_kb: u32,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        ArchiveLimits {
            max_entries: 1_000,
            max_bytes: 64 * 1024 * 1024,
            time_limit: Duration::from_secs(5),
            max_memory_kb: 256 * 1024,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveEntry {
    pub name: String,
    pub size: u64,
    /// Seconds since the Unix epoch (zip dates are read as UTC).
    pub mtime: Option<i64>,
    pub is_dir: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveListing {
    /// The first `max_entries` entries in archive order.
    pub entries: Vec<ArchiveEntry>,
    /// Entries beyond those returned.
    pub remaining: u64,
    /// `remaining` is a lower bound: a limit stopped the count.
    pub remaining_is_lower_bound: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveError {
    /// The archive (or its entries) needs a password.
    Encrypted,
    /// The archive is damaged or cut short.
    Corrupt,
    /// Not a format that can be listed.
    Unsupported,
    /// A byte or time limit was hit before any entry could be listed.
    LimitExceeded,
}

/// Time and byte budget shared by every reader of one listing.
struct Budget {
    deadline: Instant,
    bytes_left: Cell<u64>,
    /// A limit stopped a read.
    hit: Rc<Cell<bool>>,
}

/// A reader that fails once the budget is spent. Seeking is free: skipping
/// over data in a plain file reads nothing.
struct Metered<'b, R> {
    inner: R,
    budget: &'b Budget,
}

impl<R: Read> Read for Metered<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let b = self.budget;
        if buf.is_empty() {
            return Ok(0);
        }
        if b.bytes_left.get() == 0 || Instant::now() >= b.deadline {
            b.hit.set(true);
            return Err(io::Error::other("archive listing limit reached"));
        }
        let cap = buf
            .len()
            .min(usize::try_from(b.bytes_left.get()).unwrap_or(usize::MAX));
        let n = self.inner.read(&mut buf[..cap])?;
        b.bytes_left.set(b.bytes_left.get() - n as u64);
        Ok(n)
    }
}

impl<R: Seek> Seek for Metered<'_, R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.inner.seek(pos)
    }
}

/// Lists the archive in `reader`, a file called `name`. The format comes from
/// the magic bytes (`name` only decides whether a compressed stream is a tar).
pub fn archive_listing<R: Read + Seek>(
    reader: R,
    name: &str,
    limits: &ArchiveLimits,
) -> Result<ArchiveListing, ArchiveError> {
    let budget = Budget {
        deadline: Instant::now() + limits.time_limit,
        bytes_left: Cell::new(limits.max_bytes),
        hit: Rc::new(Cell::new(false)),
    };
    let mut raw = Metered {
        inner: reader,
        budget: &budget,
    };
    let mut head = Vec::new();
    (&mut raw)
        .take(SNIFF_BYTES as u64)
        .read_to_end(&mut head)
        .map_err(|_| failure(&budget))?;
    raw.seek(SeekFrom::Start(0))
        .map_err(|_| ArchiveError::Corrupt)?;
    let lower = name.to_ascii_lowercase();
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        list_zip(raw, limits, &budget)
    } else if head.starts_with(b"7z\xbc\xaf\x27\x1c") {
        list_7z(raw, limits, &budget)
    } else if head.get(257..262) == Some(b"ustar") || (lower.ends_with(".tar") && head.len() >= 512)
    {
        let mut archive = tar::Archive::new(raw);
        let entries = archive.entries_with_seek().map_err(|_| failure(&budget))?;
        list_tar(entries, limits, &budget)
    } else if let Some(decoder) = decoder(&head, raw, limits.max_memory_kb, &budget) {
        // the decoded bytes draw on a budget of their own, with the same
        // deadline and the same "a limit was hit" flag
        let decoded_budget = Budget {
            deadline: budget.deadline,
            bytes_left: Cell::new(limits.max_bytes),
            hit: budget.hit.clone(),
        };
        let mut decoded = Metered {
            inner: decoder.map_err(|_| failure(&budget))?,
            budget: &decoded_budget,
        };
        let mut inner_head = Vec::new();
        (&mut decoded)
            .take(512)
            .read_to_end(&mut inner_head)
            .map_err(|_| failure(&budget))?;
        let is_tar = inner_head.get(257..262) == Some(b"ustar")
            || (lower.contains(".tar")
                || lower.ends_with(".tgz")
                || lower.ends_with(".tbz2")
                || lower.ends_with(".txz")
                || lower.ends_with(".tzst"))
                && inner_head.len() >= 512;
        if !is_tar {
            return Err(ArchiveError::Unsupported);
        }
        let mut archive = tar::Archive::new(io::Cursor::new(inner_head).chain(decoded));
        let entries = archive.entries().map_err(|_| failure(&budget))?;
        list_tar(entries, limits, &budget)
    } else {
        Err(ArchiveError::Unsupported)
    }
}

/// Reports a decoder's memory-limit error as a limit hit.
struct MemoryLimited<'b, R> {
    inner: R,
    budget: &'b Budget,
}

impl<R: Read> Read for MemoryLimited<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf).inspect_err(|e| {
            if e.to_string().contains("mem_limit") {
                self.budget.hit.set(true);
            }
        })
    }
}

/// A decoder for a compressed stream that starts with `head`, if the magic
/// bytes say it is one.
fn decoder<'b, R: Read + 'b>(
    head: &[u8],
    raw: R,
    max_memory_kb: u32,
    budget: &'b Budget,
) -> Option<io::Result<Box<dyn Read + 'b>>> {
    Some(if head.starts_with(b"\x1f\x8b") {
        Ok(Box::new(flate2::read::MultiGzDecoder::new(raw)))
    } else if head.starts_with(b"BZh") {
        Ok(Box::new(bzip2::read::MultiBzDecoder::new(raw)))
    } else if head.starts_with(b"\xfd7zXZ\0") {
        Ok(Box::new(MemoryLimited {
            inner: lzma_rust2::XzReader::new_mem_limit(raw, true, max_memory_kb),
            budget,
        }))
    } else if head.starts_with(b"\x28\xb5\x2f\xfd") {
        ruzstd::decoding::StreamingDecoder::new(raw)
            .map(|d| Box::new(d) as Box<dyn Read + 'b>)
            .map_err(io::Error::other)
    } else {
        return None;
    })
}

/// The error for a failed read: a limit, or damage.
fn failure(budget: &Budget) -> ArchiveError {
    if budget.hit.get() {
        ArchiveError::LimitExceeded
    } else {
        ArchiveError::Corrupt
    }
}

fn list_7z<R: Read + Seek>(
    mut reader: R,
    limits: &ArchiveLimits,
    budget: &Budget,
) -> Result<ArchiveListing, ArchiveError> {
    use sevenz_rust2::{Archive, Error, Password};
    /// The 7z method id of AES-256.
    const AES: [u8; 4] = [0x06, 0xF1, 0x07, 0x01];
    // The start header says where the next header is and how big; refuse
    // before the library allocates from it.
    let len = reader.seek(SeekFrom::End(0)).map_err(|_| failure(budget))?;
    reader
        .seek(SeekFrom::Start(0))
        .map_err(|_| failure(budget))?;
    let mut start = [0u8; 32];
    reader.read_exact(&mut start).map_err(|_| failure(budget))?;
    reader
        .seek(SeekFrom::Start(0))
        .map_err(|_| failure(budget))?;
    let next_offset = u64::from_le_bytes(start[12..20].try_into().unwrap());
    let next_size = u64::from_le_bytes(start[20..28].try_into().unwrap());
    match 32u64
        .checked_add(next_offset)
        .and_then(|n| n.checked_add(next_size))
    {
        Some(end) if end <= len => {}
        _ => return Err(ArchiveError::Corrupt),
    }
    if next_size > limits.max_bytes {
        return Err(ArchiveError::LimitExceeded);
    }
    // `Archive::read` allocates by the counts and sizes it finds in the
    // header and decodes with an unlimited memory limit. So walk the header
    // first. After this: every count fits the header's own bytes; count times
    // the library's in-memory size of the item is at most `max_bytes` (files,
    // folders, coders, streams, summed over the whole header); a folder has
    // at most 64 coders and 64 in and out streams (7-Zip's own caps); no
    // LZMA/LZMA2 dictionary is over `max_memory_kb`; and an encoded header's
    // declared output is at most `max_bytes` and was decoded within that.
    // Accepted for now: the byte budget is charged twice, because the header
    // is read here and again by `Archive::read`; and those are separate
    // reads, so a file rewritten between them is not re-checked.
    validate_7z_header(
        &mut reader,
        32 + next_offset,
        next_size,
        len,
        limits,
        budget,
    )?;
    reader
        .seek(SeekFrom::Start(0))
        .map_err(|_| failure(budget))?;
    let archive = Archive::read(&mut reader, &Password::empty()).map_err(|e| match e {
        Error::PasswordRequired | Error::MaybeBadPassword(_) => ArchiveError::Encrypted,
        Error::UnsupportedVersion { .. }
        | Error::UnsupportedCompressionMethod(_)
        | Error::ExternalUnsupported
        | Error::Unsupported(_) => ArchiveError::Unsupported,
        _ => failure(budget),
    })?;
    if archive
        .blocks
        .iter()
        .any(|b| b.coders.iter().any(|c| c.encoder_method_id() == AES))
    {
        return Err(ArchiveError::Encrypted);
    }
    let total = archive.files.len();
    let listed = total.min(limits.max_entries);
    let entries = archive.files[..listed]
        .iter()
        .map(|f| ArchiveEntry {
            name: f.name().to_string(),
            size: f.size(),
            mtime: nt_to_unix(u64::from(f.last_modified_date())),
            is_dir: f.is_directory(),
        })
        .collect();
    Ok(ArchiveListing {
        entries,
        remaining: (total - listed) as u64,
        remaining_is_lower_bound: false,
    })
}

/// A cursor over header bytes. Running out of bytes is `Corrupt`.
struct HeaderBytes<'a>(&'a [u8]);

impl HeaderBytes<'_> {
    fn u8(&mut self) -> Result<u8, ArchiveError> {
        let (&b, rest) = self.0.split_first().ok_or(ArchiveError::Corrupt)?;
        self.0 = rest;
        Ok(b)
    }

    /// A 7z variable-length number.
    fn number(&mut self) -> Result<u64, ArchiveError> {
        let first = u64::from(self.u8()?);
        let mut value = 0u64;
        let mut mask = 0x80u64;
        for i in 0..8 {
            if first & mask == 0 {
                return Ok(value | ((first & (mask - 1)) << (8 * i)));
            }
            value |= u64::from(self.u8()?) << (8 * i);
            mask >>= 1;
        }
        Ok(value)
    }

    /// A count of things that each take at least one more byte of the
    /// header: more than the bytes left is a `LimitExceeded`.
    fn count(&mut self) -> Result<usize, ArchiveError> {
        let n = self.number()?;
        if n > self.0.len() as u64 {
            return Err(ArchiveError::LimitExceeded);
        }
        Ok(n as usize)
    }

    /// Like `count`, for a count the library turns into a reservation of
    /// `item` bytes each: more than `max_bytes` of them is a `LimitExceeded`.
    fn reserving(&mut self, item: usize, limits: &ArchiveLimits) -> Result<usize, ArchiveError> {
        let n = self.count()?;
        check_reservation(n, item, limits)?;
        Ok(n)
    }

    fn skip(&mut self, n: usize) -> Result<(), ArchiveError> {
        if n > self.0.len() {
            return Err(ArchiveError::Corrupt);
        }
        self.0 = &self.0[n..];
        Ok(())
    }

    /// An "all defined" byte, or a bit vector of `n` bits (padding bits in
    /// the last byte are ignored): which of the `n` items are defined.
    fn defined(&mut self, n: usize) -> Result<Vec<bool>, ArchiveError> {
        if self.u8()? != 0 {
            return Ok(vec![true; n]);
        }
        let bits = self.0.get(..n.div_ceil(8)).ok_or(ArchiveError::Corrupt)?;
        let defined = (0..n)
            .map(|i| bits[i / 8] & (0x80 >> (i % 8)) != 0)
            .collect();
        self.skip(n.div_ceil(8))?;
        Ok(defined)
    }

    /// `defined`, then 4 bytes (a CRC) for each defined item.
    fn skip_defined_crcs(&mut self, n: usize) -> Result<(), ArchiveError> {
        let set = self.defined(n)?.into_iter().filter(|d| *d).count();
        self.skip(set.checked_mul(4).ok_or(ArchiveError::Corrupt)?)
    }
}

/// Refuses `count` reservations of `item` bytes that together exceed
/// `max_bytes`.
fn check_reservation(
    count: usize,
    item: usize,
    limits: &ArchiveLimits,
) -> Result<(), ArchiveError> {
    match (count as u64).checked_mul(item as u64) {
        Some(bytes) if bytes <= limits.max_bytes => Ok(()),
        _ => Err(ArchiveError::LimitExceeded),
    }
}

/// Bytes the library reserves per file, folder and coder. A stream (a pack
/// stream, an output stream with its unpack size, a bind pair, a sub-stream
/// with its size and CRC) is charged a flat 32 bytes, at or above what any of
/// those takes.
const FILE_BYTES: usize = std::mem::size_of::<sevenz_rust2::ArchiveEntry>();
const FOLDER_BYTES: usize = std::mem::size_of::<sevenz_rust2::Block>();
const CODER_BYTES: usize = std::mem::size_of::<sevenz_rust2::Coder>();
const STREAM_BYTES: usize = 32;

/// Counts over every folder of one UnpackInfo: the library keeps a `Vec` per
/// folder for each, so what matters is their sum.
#[derive(Default)]
struct FolderTotals {
    coders: usize,
    bind_pairs: usize,
    packed: usize,
}

/// What the validator keeps of a folder (a 7z "block").
struct FolderFacts {
    /// The one coder's method and properties, when it has just one.
    single: Option<(Vec<u8>, Vec<u8>)>,
    has_aes: bool,
    unpack_sizes: Vec<u64>,
    has_crc: bool,
}

/// What the validator keeps of a StreamsInfo.
struct StreamsFacts {
    pack_pos: u64,
    pack_sizes: Vec<u64>,
    folders: Vec<FolderFacts>,
}

/// Reads the 7z next header at `offset` (`size` bytes, already checked to
/// lie in the file and within `max_bytes`) through the metered `reader` and
/// walks it: see `list_7z`.
fn validate_7z_header<R: Read + Seek>(
    reader: &mut R,
    offset: u64,
    size: u64,
    file_len: u64,
    limits: &ArchiveLimits,
    budget: &Budget,
) -> Result<(), ArchiveError> {
    const K_HEADER: u8 = 0x01;
    const K_ENCODED_HEADER: u8 = 0x17;
    reader
        .seek(SeekFrom::Start(offset))
        .map_err(|_| failure(budget))?;
    let mut next = Vec::new();
    reader
        .take(size)
        .read_to_end(&mut next)
        .map_err(|_| failure(budget))?;
    if next.len() as u64 != size {
        return Err(ArchiveError::Corrupt);
    }
    let mut h = HeaderBytes(&next);
    match h.u8()? {
        K_HEADER => walk_7z_header(&mut h, limits),
        K_ENCODED_HEADER => {
            let streams = walk_7z_streams_info(&mut h, limits)?;
            let plain = decode_7z_header(reader, &streams, file_len, budget)?;
            let mut h = HeaderBytes(&plain);
            if h.u8()? != K_HEADER {
                return Err(ArchiveError::Corrupt);
            }
            walk_7z_header(&mut h, limits)
        }
        _ => Err(ArchiveError::Corrupt),
    }
}

/// Decodes the encoded header: one LZMA or LZMA2 coder, its output no more
/// than `max_bytes`, its decoder no more than `max_memory_kb`.
fn decode_7z_header<R: Read + Seek>(
    reader: &mut R,
    streams: &StreamsFacts,
    file_len: u64,
    budget: &Budget,
) -> Result<Vec<u8>, ArchiveError> {
    use lzma_rust2::{Lzma2Reader, LzmaReader};
    let folder = streams.folders.first().ok_or(ArchiveError::Corrupt)?;
    if streams.folders.iter().any(|f| f.has_aes) {
        return Err(ArchiveError::Encrypted);
    }
    let (method, props) = folder.single.as_ref().ok_or(ArchiveError::Unsupported)?;
    let declared = *folder.unpack_sizes.first().ok_or(ArchiveError::Corrupt)?;
    let pack_size = *streams.pack_sizes.first().ok_or(ArchiveError::Corrupt)?;
    let start = 32u64.saturating_add(streams.pack_pos);
    match start.checked_add(pack_size) {
        Some(end) if end <= file_len => {}
        _ => return Err(ArchiveError::Corrupt),
    }
    reader
        .seek(SeekFrom::Start(start))
        .map_err(|_| failure(budget))?;
    let input = reader.take(pack_size);
    let decoder: Box<dyn Read + '_> = match method.as_slice() {
        LZMA2_ID => {
            let dict = lzma2_dictionary(props)?;
            Box::new(Lzma2Reader::new(input, dict, None))
        }
        LZMA_ID => {
            let (props_byte, dict) = lzma_dictionary(props)?;
            Box::new(
                LzmaReader::new_with_props(input, declared, props_byte, dict, None)
                    .map_err(|_| ArchiveError::Corrupt)?,
            )
        }
        _ => return Err(ArchiveError::Unsupported),
    };
    let mut plain = Vec::new();
    decoder
        .take(declared + 1)
        .read_to_end(&mut plain)
        .map_err(|_| failure(budget))?;
    if plain.len() as u64 != declared {
        return Err(ArchiveError::Corrupt);
    }
    Ok(plain)
}

const LZMA_ID: &[u8] = &[0x03, 0x01, 0x01];
const LZMA2_ID: &[u8] = &[0x21];
const AES_ID: &[u8] = &[0x06, 0xF1, 0x07, 0x01];
const K_END: u8 = 0x00;
const K_SIZE: u8 = 0x09;
const K_CRC: u8 = 0x0A;
const K_NAME: u8 = 0x11;
/// 7-Zip's own scan caps (7zIn.cpp): coders, and in and out streams, per folder.
const MAX_CODERS_PER_FOLDER: usize = 64;
const MAX_STREAMS_PER_FOLDER: u64 = 64;

fn lzma2_dictionary(props: &[u8]) -> Result<u32, ArchiveError> {
    match props.first() {
        Some(&b) if b < 40 => Ok((2 | u32::from(b & 1)) << (b / 2 + 11)),
        Some(&40) => Ok(u32::MAX),
        _ => Err(ArchiveError::Corrupt),
    }
}

fn lzma_dictionary(props: &[u8]) -> Result<(u8, u32), ArchiveError> {
    match props {
        [b, d @ ..] if d.len() >= 4 => Ok((*b, u32::from_le_bytes(d[..4].try_into().unwrap()))),
        _ => Err(ArchiveError::Corrupt),
    }
}

/// Walks a plain `Header` (after its id byte).
fn walk_7z_header(h: &mut HeaderBytes, limits: &ArchiveLimits) -> Result<(), ArchiveError> {
    const K_ARCHIVE_PROPERTIES: u8 = 0x02;
    const K_MAIN_STREAMS_INFO: u8 = 0x04;
    const K_FILES_INFO: u8 = 0x05;
    let mut nid = h.u8()?;
    if nid == K_ARCHIVE_PROPERTIES {
        loop {
            if h.u8()? == K_END {
                break;
            }
            let n = h.count()?;
            h.skip(n)?;
        }
        nid = h.u8()?;
    }
    if nid == K_MAIN_STREAMS_INFO {
        walk_7z_streams_info(h, limits)?;
        nid = h.u8()?;
    }
    if nid == K_FILES_INFO {
        h.reserving(FILE_BYTES, limits)?;
        loop {
            let id = h.u8()?;
            if id == K_END {
                break;
            }
            let n = h.count()?;
            // the library reads a name block as `size - 1`
            if id == K_NAME && n == 0 {
                return Err(ArchiveError::Corrupt);
            }
            h.skip(n)?;
        }
        nid = h.u8()?;
    }
    if nid != K_END {
        return Err(ArchiveError::Corrupt);
    }
    Ok(())
}

/// Walks a StreamsInfo (PackInfo, UnpackInfo, SubStreamsInfo).
fn walk_7z_streams_info(
    h: &mut HeaderBytes,
    limits: &ArchiveLimits,
) -> Result<StreamsFacts, ArchiveError> {
    const K_PACK_INFO: u8 = 0x06;
    const K_UNPACK_INFO: u8 = 0x07;
    const K_SUB_STREAMS_INFO: u8 = 0x08;
    let mut facts = StreamsFacts {
        pack_pos: 0,
        pack_sizes: Vec::new(),
        folders: Vec::new(),
    };
    let mut nid = h.u8()?;
    if nid == K_PACK_INFO {
        walk_7z_pack_info(h, &mut facts, limits)?;
        nid = h.u8()?;
    }
    if nid == K_UNPACK_INFO {
        walk_7z_unpack_info(h, &mut facts, limits)?;
        nid = h.u8()?;
    }
    if nid == K_SUB_STREAMS_INFO {
        walk_7z_sub_streams_info(h, &facts, limits)?;
        nid = h.u8()?;
    }
    if nid != K_END {
        return Err(ArchiveError::Corrupt);
    }
    Ok(facts)
}

fn walk_7z_pack_info(
    h: &mut HeaderBytes,
    facts: &mut StreamsFacts,
    limits: &ArchiveLimits,
) -> Result<(), ArchiveError> {
    facts.pack_pos = h.number()?;
    let n = h.reserving(STREAM_BYTES, limits)?;
    let mut nid = h.u8()?;
    if nid == K_SIZE {
        for _ in 0..n {
            facts.pack_sizes.push(h.number()?);
        }
        nid = h.u8()?;
    }
    if nid == K_CRC {
        h.skip_defined_crcs(n)?;
        nid = h.u8()?;
    }
    if nid != K_END {
        return Err(ArchiveError::Corrupt);
    }
    Ok(())
}

fn walk_7z_unpack_info(
    h: &mut HeaderBytes,
    facts: &mut StreamsFacts,
    limits: &ArchiveLimits,
) -> Result<(), ArchiveError> {
    const K_FOLDER: u8 = 0x0B;
    const K_CODERS_UNPACK_SIZE: u8 = 0x0C;
    if h.u8()? != K_FOLDER {
        return Err(ArchiveError::Corrupt);
    }
    let num_folders = h.reserving(FOLDER_BYTES, limits)?;
    if h.u8()? != 0 {
        return Err(ArchiveError::Unsupported);
    }
    // Output streams over all folders: each needs a size further on.
    let mut total_out = 0usize;
    let mut out_streams = Vec::new();
    let mut totals = FolderTotals::default();
    for _ in 0..num_folders {
        let (folder, outs) = walk_7z_folder(h, limits, &mut totals)?;
        total_out = total_out.checked_add(outs).ok_or(ArchiveError::Corrupt)?;
        check_reservation(total_out, STREAM_BYTES, limits)?;
        if total_out > h.0.len() {
            return Err(ArchiveError::LimitExceeded);
        }
        out_streams.push(outs);
        facts.folders.push(folder);
    }
    if h.u8()? != K_CODERS_UNPACK_SIZE {
        return Err(ArchiveError::Corrupt);
    }
    for (folder, outs) in facts.folders.iter_mut().zip(out_streams) {
        for _ in 0..outs {
            let size = h.number()?;
            if size > limits.max_bytes {
                return Err(ArchiveError::LimitExceeded);
            }
            folder.unpack_sizes.push(size);
        }
    }
    let mut nid = h.u8()?;
    if nid == K_CRC {
        let defined = h.defined(num_folders)?;
        for (folder, d) in facts.folders.iter_mut().zip(defined) {
            folder.has_crc = d;
            if d {
                h.skip(4)?;
            }
        }
        nid = h.u8()?;
    }
    if nid != K_END {
        return Err(ArchiveError::Corrupt);
    }
    Ok(())
}

/// Walks one folder: its coders and bind pairs. Returns the facts and the
/// number of output streams.
fn walk_7z_folder(
    h: &mut HeaderBytes,
    limits: &ArchiveLimits,
    totals: &mut FolderTotals,
) -> Result<(FolderFacts, usize), ArchiveError> {
    let num_coders = h.count()?;
    if num_coders > MAX_CODERS_PER_FOLDER {
        return Err(ArchiveError::Unsupported);
    }
    totals.coders += num_coders;
    check_reservation(totals.coders, CODER_BYTES, limits)?;
    let mut total_in = 0u64;
    let mut total_out = 0u64;
    let mut single = None;
    let mut has_aes = false;
    for _ in 0..num_coders {
        let bits = h.u8()?;
        let id_size = usize::from(bits & 0x0F);
        let complex = bits & 0x10 != 0;
        let has_props = bits & 0x20 != 0;
        if bits & 0x80 != 0 {
            return Err(ArchiveError::Corrupt);
        }
        let id = h.0.get(..id_size).ok_or(ArchiveError::Corrupt)?.to_vec();
        h.skip(id_size)?;
        if complex {
            total_in = total_in
                .checked_add(h.number()?)
                .ok_or(ArchiveError::Corrupt)?;
            total_out = total_out
                .checked_add(h.number()?)
                .ok_or(ArchiveError::Corrupt)?;
        } else {
            total_in = total_in.checked_add(1).ok_or(ArchiveError::Corrupt)?;
            total_out = total_out.checked_add(1).ok_or(ArchiveError::Corrupt)?;
        }
        let mut props = Vec::new();
        if has_props {
            let n = h.count()?;
            props = h.0[..n].to_vec();
            h.skip(n)?;
        }
        match id.as_slice() {
            LZMA2_ID => {
                let kb = lzma_rust2::lzma2_get_memory_usage(lzma2_dictionary(&props)?);
                if kb > limits.max_memory_kb {
                    return Err(ArchiveError::LimitExceeded);
                }
            }
            LZMA_ID => {
                let (props_byte, dict) = lzma_dictionary(&props)?;
                let kb = lzma_rust2::lzma_get_memory_usage_by_props(dict, props_byte)
                    .map_err(|_| ArchiveError::Corrupt)?;
                if kb > limits.max_memory_kb {
                    return Err(ArchiveError::LimitExceeded);
                }
            }
            AES_ID => has_aes = true,
            _ => {}
        }
        if num_coders == 1 {
            single = Some((id, props));
        }
    }
    if total_out == 0 {
        return Err(ArchiveError::Corrupt);
    }
    if total_in > MAX_STREAMS_PER_FOLDER || total_out > MAX_STREAMS_PER_FOLDER {
        return Err(ArchiveError::Unsupported);
    }
    let bind_pairs = total_out - 1;
    let packed = total_in
        .checked_sub(bind_pairs)
        .ok_or(ArchiveError::Corrupt)?;
    // Both are at most 64 now; what they add up to over every folder is
    // what the library reserves.
    totals.bind_pairs += bind_pairs as usize;
    totals.packed += packed as usize;
    check_reservation(totals.bind_pairs, STREAM_BYTES, limits)?;
    check_reservation(totals.packed, STREAM_BYTES, limits)?;
    for _ in 0..bind_pairs {
        h.number()?;
        h.number()?;
    }
    if packed != 1 {
        for _ in 0..packed {
            h.number()?;
        }
    }
    let folder = FolderFacts {
        single,
        has_aes,
        unpack_sizes: Vec::new(),
        has_crc: false,
    };
    Ok((folder, total_out as usize))
}

fn walk_7z_sub_streams_info(
    h: &mut HeaderBytes,
    facts: &StreamsFacts,
    limits: &ArchiveLimits,
) -> Result<(), ArchiveError> {
    const K_NUM_UNPACK_STREAM: u8 = 0x0D;
    let mut per_folder = vec![1usize; facts.folders.len()];
    let mut nid = h.u8()?;
    if nid == K_NUM_UNPACK_STREAM {
        let mut total = 0usize;
        for n in per_folder.iter_mut() {
            // Each stream is a file, which has a name further on.
            *n = h.count()?;
            total = total.checked_add(*n).ok_or(ArchiveError::Corrupt)?;
            check_reservation(total, STREAM_BYTES, limits)?;
            if total > h.0.len() {
                return Err(ArchiveError::LimitExceeded);
            }
        }
        nid = h.u8()?;
    }
    if nid == K_SIZE {
        for n in &per_folder {
            for _ in 1..*n {
                h.number()?;
            }
        }
        nid = h.u8()?;
    }
    let digests: usize = per_folder
        .iter()
        .zip(&facts.folders)
        .filter(|(n, f)| **n != 1 || !f.has_crc)
        .map(|(n, _)| *n)
        .sum();
    if nid == K_CRC {
        h.skip_defined_crcs(digests)?;
        nid = h.u8()?;
    }
    if nid != K_END {
        return Err(ArchiveError::Corrupt);
    }
    Ok(())
}

/// A Windows FILETIME (100 ns ticks since 1601) as Unix seconds; 0 is unset.
fn nt_to_unix(ticks: u64) -> Option<i64> {
    const EPOCH_DIFF_SECS: i64 = 11_644_473_600;
    (ticks != 0).then(|| (ticks / 10_000_000) as i64 - EPOCH_DIFF_SECS)
}

fn list_tar<R: Read>(
    entries: tar::Entries<'_, R>,
    limits: &ArchiveLimits,
    budget: &Budget,
) -> Result<ArchiveListing, ArchiveError> {
    let mut listing = ArchiveListing {
        entries: Vec::new(),
        remaining: 0,
        remaining_is_lower_bound: false,
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(_) if budget.hit.get() => {
                if listing.entries.is_empty() {
                    return Err(ArchiveError::LimitExceeded);
                }
                listing.remaining_is_lower_bound = true;
                break;
            }
            Err(_) => return Err(ArchiveError::Corrupt),
        };
        if entry.header().entry_type().is_pax_global_extensions() {
            continue;
        }
        if listing.entries.len() >= limits.max_entries {
            listing.remaining += 1;
            continue;
        }
        listing.entries.push(ArchiveEntry {
            name: String::from_utf8_lossy(&entry.path_bytes()).into_owned(),
            size: entry.size(),
            mtime: entry
                .header()
                .mtime()
                .ok()
                .and_then(|m| i64::try_from(m).ok()),
            is_dir: entry.header().entry_type().is_dir(),
        });
    }
    Ok(listing)
}

fn list_zip<R: Read + Seek>(
    reader: R,
    limits: &ArchiveLimits,
    budget: &Budget,
) -> Result<ArchiveListing, ArchiveError> {
    let mut reader = reader;
    check_zip_directory(&mut reader, limits, budget)?;
    let mut zip = zip::ZipArchive::new(reader).map_err(|e| match e {
        zip::result::ZipError::UnsupportedArchive(_) => ArchiveError::Unsupported,
        _ => failure(budget),
    })?;
    let total = zip.len();
    let mut entries = Vec::new();
    let mut encrypted = false;
    for i in 0..total {
        let file = zip.by_index_raw(i).map_err(|_| failure(budget))?;
        encrypted |= file.encrypted();
        if i >= limits.max_entries {
            continue;
        }
        entries.push(ArchiveEntry {
            name: file.name().map_or_else(
                |_| String::from_utf8_lossy(file.name_raw()).into_owned(),
                |n| n.into_owned(),
            ),
            size: file.size(),
            mtime: file.last_modified().and_then(dos_to_unix),
            is_dir: file.is_dir(),
        });
    }
    // names are not encrypted, but an archive with a password is reported as
    // one wherever the encrypted entry sits
    if encrypted {
        return Err(ArchiveError::Encrypted);
    }
    Ok(ArchiveListing {
        entries,
        remaining: (total - total.min(limits.max_entries)) as u64,
        remaining_is_lower_bound: false,
    })
}

/// The most entries a zip central directory may declare.
const MAX_ZIP_ENTRIES: u64 = 100_000;
/// The most bytes a zip central directory may take.
const MAX_ZIP_DIRECTORY: u64 = 16 * 1024 * 1024;

/// Reads the end-of-central-directory record (and the ZIP64 one) and
/// refuses a directory that declares too many entries or bytes, before the
/// zip library allocates for it. Anything unparsable is left to the library.
fn check_zip_directory<R: Read + Seek>(
    reader: &mut R,
    limits: &ArchiveLimits,
    budget: &Budget,
) -> Result<(), ArchiveError> {
    let io = |_| failure(budget);
    let len = reader.seek(SeekFrom::End(0)).map_err(io)?;
    let tail_len = len.min(22 + 65_535);
    reader.seek(SeekFrom::Start(len - tail_len)).map_err(io)?;
    let mut tail = vec![0u8; tail_len as usize];
    reader.read_exact(&mut tail).map_err(io)?;
    let u16_at =
        |b: &[u8], o: usize| u64::from(u16::from_le_bytes(b[o..o + 2].try_into().unwrap()));
    let u32_at =
        |b: &[u8], o: usize| u64::from(u32::from_le_bytes(b[o..o + 4].try_into().unwrap()));
    let u64_at = |b: &[u8], o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    let found = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| tail[i..].starts_with(b"PK\x05\x06"));
    let (mut entries, mut size) = match found {
        Some(i) => (u16_at(&tail[i..], 10), u32_at(&tail[i..], 12)),
        None => {
            reader.seek(SeekFrom::Start(0)).map_err(io)?;
            return Ok(());
        }
    };
    let i = found.unwrap();
    if (entries == 0xFFFF || size == 0xFFFF_FFFF)
        && i >= 20
        && tail[i - 20..].starts_with(b"PK\x06\x07")
    {
        let at = u64_at(&tail[i - 20..], 8);
        if at.checked_add(56).is_some_and(|end| end <= len) {
            reader.seek(SeekFrom::Start(at)).map_err(io)?;
            let mut record = [0u8; 56];
            reader.read_exact(&mut record).map_err(io)?;
            if record.starts_with(b"PK\x06\x06") {
                entries = u64_at(&record, 32);
                size = u64_at(&record, 40);
            }
        }
    }
    reader.seek(SeekFrom::Start(0)).map_err(io)?;
    if entries > MAX_ZIP_ENTRIES || size > MAX_ZIP_DIRECTORY.min(limits.max_bytes) {
        return Err(ArchiveError::LimitExceeded);
    }
    Ok(())
}

/// A zip (MS-DOS) date as Unix seconds, read as UTC.
fn dos_to_unix(t: zip::DateTime) -> Option<i64> {
    let (y, m, d) = (
        i64::from(t.year()),
        i64::from(t.month()),
        i64::from(t.day()),
    );
    // days from civil (Howard Hinnant)
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(
        days * 86_400
            + i64::from(t.hour()) * 3_600
            + i64::from(t.minute()) * 60
            + i64::from(t.second()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    /// (name, bytes) fixtures; a name ending in `/` is a directory.
    const FILES: [(&str, &[u8]); 3] = [
        ("docs/", b""),
        ("docs/a.txt", b"hello"),
        ("b.bin", b"0123456789"),
    ];

    fn expected() -> Vec<(String, u64, bool)> {
        FILES
            .iter()
            .map(|(n, b)| {
                (
                    n.trim_end_matches('/').to_string(),
                    b.len() as u64,
                    n.ends_with('/'),
                )
            })
            .collect()
    }

    fn summary(l: &ArchiveListing) -> Vec<(String, u64, bool)> {
        l.entries
            .iter()
            .map(|e| (e.name.trim_end_matches('/').to_string(), e.size, e.is_dir))
            .collect()
    }

    fn list(bytes: Vec<u8>, name: &str) -> Result<ArchiveListing, ArchiveError> {
        archive_listing(Cursor::new(bytes), name, &ArchiveLimits::default())
    }

    fn tar_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut b = tar::Builder::new(Vec::new());
        for (name, data) in files {
            let mut h = tar::Header::new_gnu();
            h.set_mtime(1_700_000_000);
            h.set_mode(0o644);
            if name.ends_with('/') {
                h.set_entry_type(tar::EntryType::Directory);
                h.set_size(0);
            } else {
                h.set_size(data.len() as u64);
            }
            b.append_data(&mut h, name, *data).unwrap();
        }
        b.into_inner().unwrap()
    }

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .last_modified_time(
                zip::DateTime::from_date_and_time(2023, 11, 14, 22, 13, 20).unwrap(),
            );
        for (name, data) in files {
            if name.ends_with('/') {
                w.add_directory(*name, opts).unwrap();
            } else {
                w.start_file(*name, opts).unwrap();
                w.write_all(data).unwrap();
            }
        }
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn a_tar_lists_its_entries_with_sizes_dates_and_directory_flags() {
        let l = list(tar_of(&FILES), "x.tar").unwrap();
        assert_eq!(summary(&l), expected());
        assert_eq!(l.entries[1].mtime, Some(1_700_000_000));
        assert_eq!(l.remaining, 0);
        assert!(!l.remaining_is_lower_bound);
    }

    #[test]
    fn a_zip_lists_its_entries_with_sizes_dates_and_directory_flags() {
        let l = list(zip_of(&FILES), "x.zip").unwrap();
        assert_eq!(summary(&l), expected());
        // 2023-11-14 22:13:20 read as UTC
        assert_eq!(l.entries[1].mtime, Some(1_700_000_000));
        assert_eq!(l.remaining, 0);
    }

    fn gz(bytes: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        e.write_all(bytes).unwrap();
        e.finish().unwrap()
    }

    fn bz2(bytes: &[u8]) -> Vec<u8> {
        let mut e = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
        e.write_all(bytes).unwrap();
        e.finish().unwrap()
    }

    fn xz(bytes: &[u8]) -> Vec<u8> {
        let mut w =
            lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
        w.write_all(bytes).unwrap();
        w.finish().unwrap()
    }

    fn zst(bytes: &[u8]) -> Vec<u8> {
        ruzstd::encoding::compress_to_vec(bytes, ruzstd::encoding::CompressionLevel::Fastest)
    }

    #[test]
    fn compressed_tars_list_like_plain_ones() {
        let tar = tar_of(&FILES);
        for (name, bytes) in [
            ("a.tar.gz", gz(&tar)),
            ("a.tgz", gz(&tar)),
            ("a.tar.bz2", bz2(&tar)),
            ("a.tar.xz", xz(&tar)),
            ("a.tar.zst", zst(&tar)),
        ] {
            let l = list(bytes, name).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!(summary(&l), expected(), "{name}");
            assert_eq!(l.entries[1].mtime, Some(1_700_000_000), "{name}");
        }
    }

    #[test]
    fn a_compressed_file_that_is_not_a_tar_is_unsupported() {
        assert_eq!(
            list(gz(b"just some text, not a tar"), "notes.txt.gz"),
            Err(ArchiveError::Unsupported)
        );
    }

    fn sevenz_of(files: &[(&str, &[u8])], password: Option<(&str, bool)>) -> Vec<u8> {
        use sevenz_rust2::{ArchiveEntry, ArchiveWriter, Password, encoder_options::*};
        let mut w = ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
        if let Some((pw, encrypt_header)) = password {
            w.set_encrypt_header(encrypt_header);
            w.set_content_methods(vec![
                AesEncoderOptions::new(Password::new(pw)).into(),
                Lzma2Options::from_level(1).into(),
            ]);
        }
        for (name, data) in files {
            if name.ends_with('/') {
                w.push_archive_entry::<&[u8]>(ArchiveEntry::new_directory(name), None)
                    .unwrap();
            } else {
                w.push_archive_entry(ArchiveEntry::new_file(name), Some(*data))
                    .unwrap();
            }
        }
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn a_7z_lists_its_entries_with_sizes_and_directory_flags() {
        let l = list(sevenz_of(&FILES, None), "x.7z").unwrap();
        assert_eq!(summary(&l), expected());
        assert_eq!(l.remaining, 0);
    }

    #[test]
    fn an_encrypted_7z_is_an_encrypted_error_with_or_without_encrypted_names() {
        for encrypt_header in [false, true] {
            assert_eq!(
                list(sevenz_of(&FILES, Some(("pw", encrypt_header))), "x.7z"),
                Err(ArchiveError::Encrypted),
                "encrypted header: {encrypt_header}"
            );
        }
    }

    #[test]
    fn an_encrypted_zip_is_an_encrypted_error() {
        use zip::unstable::write::FileOptionsExt;
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .with_deprecated_encryption(b"pw")
            .unwrap();
        w.start_file("secret.txt", opts).unwrap();
        w.write_all(b"hidden").unwrap();
        let bytes = w.finish().unwrap().into_inner();
        assert_eq!(list(bytes, "x.zip"), Err(ArchiveError::Encrypted));
    }

    #[test]
    fn damaged_archives_are_corrupt_errors() {
        let zip = zip_of(&FILES);
        let tar_gz = gz(&tar_of(&FILES));
        let sevenz = sevenz_of(&FILES, None);
        let tar = tar_of(&FILES);
        let mut garbage_7z = b"7z\xbc\xaf\x27\x1c\0\x04".to_vec();
        garbage_7z.extend([0xAB; 64]);
        for (name, bytes) in [
            // the end of central directory is gone
            ("a.zip", zip[..zip.len() - 30].to_vec()),
            ("a.zip", [b"PK\x03\x04".to_vec(), vec![7; 100]].concat()),
            ("a.tar.gz", tar_gz[..tar_gz.len() / 2].to_vec()),
            ("a.tar.gz", [b"\x1f\x8b".to_vec(), vec![9; 50]].concat()),
            ("a.7z", sevenz[..sevenz.len() - 10].to_vec()),
            ("a.7z", garbage_7z),
            // a header that fails its checksum
            ("a.tar", {
                let mut t = tar.clone();
                t[148] ^= 0x55;
                t
            }),
        ] {
            assert_eq!(list(bytes, name), Err(ArchiveError::Corrupt), "{name}");
        }
    }

    #[test]
    fn anything_else_is_unsupported() {
        assert_eq!(
            list(b"Rar!\x1a\x07\0 and more".to_vec(), "a.rar"),
            Err(ArchiveError::Unsupported)
        );
        assert_eq!(
            list(Vec::new(), "empty.zip"),
            Err(ArchiveError::Unsupported)
        );
    }

    const FIVE: [(&str, &[u8]); 5] = [
        ("1", b"a"),
        ("2", b"bb"),
        ("3", b"ccc"),
        ("4", b"d"),
        ("5", b"e"),
    ];

    #[test]
    fn an_archive_over_the_entry_limit_returns_the_first_n_and_the_rest_counted() {
        let limits = ArchiveLimits {
            max_entries: 2,
            ..ArchiveLimits::default()
        };
        let tar = tar_of(&FIVE);
        for (name, bytes) in [
            ("a.tar", tar.clone()),
            ("a.zip", zip_of(&FIVE)),
            ("a.7z", sevenz_of(&FIVE, None)),
            ("a.tar.gz", gz(&tar)),
            ("a.tar.xz", xz(&tar)),
        ] {
            let l = archive_listing(Cursor::new(bytes), name, &limits).unwrap();
            let names: Vec<_> = l.entries.iter().map(|e| e.name.as_str()).collect();
            assert_eq!(names, ["1", "2"], "{name}");
            assert_eq!(
                (l.remaining, l.remaining_is_lower_bound),
                (3, false),
                "{name}"
            );
        }
    }

    /// A tar.gz of `n` empty files: tiny compressed, `512 * n` bytes decoded.
    fn many_entries_tar_gz(n: usize) -> Vec<u8> {
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for i in 0..n {
            let mut h = tar::Header::new_gnu();
            h.set_size(0);
            b.append_data(&mut h, format!("f{i}"), io::empty()).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn the_byte_limit_stops_counting_and_marks_the_count_as_a_lower_bound() {
        let bomb = many_entries_tar_gz(20_000);
        let limits = ArchiveLimits {
            max_entries: 10,
            max_bytes: 100 * 1024,
            ..ArchiveLimits::default()
        };
        let l = archive_listing(Cursor::new(bomb.clone()), "a.tar.gz", &limits).unwrap();
        assert_eq!(l.entries.len(), 10);
        assert!(l.remaining > 0 && l.remaining < 19_990, "{}", l.remaining);
        assert!(l.remaining_is_lower_bound);
        // and with room it counts them all
        let limits = ArchiveLimits {
            max_entries: 10,
            ..ArchiveLimits::default()
        };
        let l = archive_listing(Cursor::new(bomb), "a.tar.gz", &limits).unwrap();
        assert_eq!((l.remaining, l.remaining_is_lower_bound), (19_990, false));
    }

    #[test]
    fn a_limit_hit_before_any_entry_is_a_limit_error() {
        let bomb = many_entries_tar_gz(100);
        let tiny = ArchiveLimits {
            max_bytes: 100,
            ..ArchiveLimits::default()
        };
        assert_eq!(
            archive_listing(Cursor::new(bomb.clone()), "a.tar.gz", &tiny),
            Err(ArchiveError::LimitExceeded)
        );
        let no_time = ArchiveLimits {
            time_limit: Duration::ZERO,
            ..ArchiveLimits::default()
        };
        for (name, bytes) in [("a.tar.gz", bomb), ("a.zip", zip_of(&FILES))] {
            assert_eq!(
                archive_listing(Cursor::new(bytes), name, &no_time),
                Err(ArchiveError::LimitExceeded),
                "{name}"
            );
        }
    }

    #[test]
    fn crafted_archives_are_bounded() {
        // an end-of-central-directory record that claims 65535 entries
        let mut zip = zip_of(&FILES);
        let eocd = zip.len() - 22;
        zip[eocd + 8..eocd + 12].copy_from_slice(&[0xFF; 4]);
        assert_eq!(list(zip, "a.zip"), Err(ArchiveError::Corrupt));
        // a path 3000 components deep
        let deep = vec!["d"; 3000].join("/") + "/f.txt";
        let l = list(tar_of(&[(deep.as_str(), b"x")]), "a.tar").unwrap();
        assert_eq!(l.entries[0].name, deep);
        // thousands of 512-byte headers with a decoded-bytes limit below their size
        let limits = ArchiveLimits {
            max_bytes: 1024 * 1024,
            ..ArchiveLimits::default()
        };
        let l = archive_listing(Cursor::new(many_entries_tar_gz(5_000)), "a.tgz", &limits).unwrap();
        assert_eq!(l.entries.len(), 1000);
        assert!(l.remaining_is_lower_bound);
    }

    /// A 7z that is only a start header (with a valid CRC) pointing at a
    /// next header of the given offset and size, plus `extra` filler bytes.
    fn sevenz_start_header(offset: u64, size: u64, extra: usize) -> Vec<u8> {
        let mut tail = Vec::new();
        tail.extend(offset.to_le_bytes());
        tail.extend(size.to_le_bytes());
        tail.extend(0u32.to_le_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(&tail);
        let mut b = b"7z\xbc\xaf\x27\x1c\0\x04".to_vec();
        b.extend(crc.sum().to_le_bytes());
        b.extend(tail);
        b.extend(vec![0u8; extra]);
        b
    }

    #[test]
    fn crafted_7z_start_headers_are_refused_before_anything_is_allocated() {
        // a next header far larger than the file
        assert_eq!(
            list(sevenz_start_header(0, 1 << 40, 16), "a.7z"),
            Err(ArchiveError::Corrupt)
        );
        // an offset beyond the end, and one that overflows
        assert_eq!(
            list(sevenz_start_header(1000, 4, 16), "a.7z"),
            Err(ArchiveError::Corrupt)
        );
        assert_eq!(
            list(sevenz_start_header(u64::MAX, 8, 16), "a.7z"),
            Err(ArchiveError::Corrupt)
        );
        // a next header that fits the file but not the byte limit
        let limits = ArchiveLimits {
            max_bytes: 1024,
            ..ArchiveLimits::default()
        };
        assert_eq!(
            archive_listing(
                Cursor::new(sevenz_start_header(0, 4096, 4096)),
                "a.7z",
                &limits
            ),
            Err(ArchiveError::LimitExceeded)
        );
    }

    /// A 7z file: start header, `pack` bytes, then `next` as the next header.
    /// Both CRCs are valid, so only the validator can refuse it.
    fn sevenz_file(pack: &[u8], next: &[u8]) -> Vec<u8> {
        let crc = |b: &[u8]| {
            let mut c = flate2::Crc::new();
            c.update(b);
            c.sum()
        };
        let mut tail = Vec::new();
        tail.extend((pack.len() as u64).to_le_bytes());
        tail.extend((next.len() as u64).to_le_bytes());
        tail.extend(crc(next).to_le_bytes());
        let mut b = b"7z\xbc\xaf\x27\x1c\0\x04".to_vec();
        b.extend(crc(&tail).to_le_bytes());
        b.extend(tail);
        b.extend(pack);
        b.extend(next);
        b
    }

    /// A 7z variable-length number (always the 9-byte form above 127).
    fn num(n: u64) -> Vec<u8> {
        if n < 0x80 {
            vec![n as u8]
        } else {
            let mut v = vec![0xFF];
            v.extend(n.to_le_bytes());
            v
        }
    }

    /// A plain header whose UnpackInfo holds `folders` (already encoded).
    fn plain_header_with_folders(folders: &[u8], count: u64) -> Vec<u8> {
        // Header, MainStreamsInfo, UnpackInfo, Folder, count, not external
        let mut h = vec![0x01, 0x04, 0x07, 0x0B];
        h.extend(num(count));
        h.push(0);
        h.extend(folders);
        h
    }

    /// One simple LZMA2 coder with the given properties byte, as a folder.
    fn lzma2_folder(prop: u8) -> Vec<u8> {
        vec![1, 0x21, 0x21, 1, prop]
    }

    fn limits_kb(max_memory_kb: u32) -> ArchiveLimits {
        ArchiveLimits {
            max_memory_kb,
            ..ArchiveLimits::default()
        }
    }

    /// An encoded-header 7z whose single LZMA2 folder declares `declared`
    /// bytes of output and whose pack stream is `pack`.
    fn encoded_header_7z(declared: u64, pack: &[u8]) -> Vec<u8> {
        let mut next = vec![0x17, 0x06, 0x00, 0x01, 0x09];
        next.extend(num(pack.len() as u64));
        next.push(0x00);
        next.extend([0x07, 0x0B, 1, 0]);
        next.extend(lzma2_folder(0x10));
        next.push(0x0C);
        next.extend(num(declared));
        next.extend([0x00, 0x00]);
        sevenz_file(pack, &next)
    }

    fn lzma2(bytes: &[u8]) -> Vec<u8> {
        let mut w =
            lzma_rust2::Lzma2Writer::new(Vec::new(), lzma_rust2::Lzma2Options::with_preset(1));
        w.write_all(bytes).unwrap();
        w.finish().unwrap()
    }

    #[test]
    fn an_encoded_header_declaring_a_huge_unpack_size_is_refused_before_it_is_allocated() {
        let small = ArchiveLimits {
            max_bytes: 1 << 20,
            ..ArchiveLimits::default()
        };
        // 2 GiB first: the unfixed code survives it and fails the assertion
        // (and so never reaches 1 TiB, which would abort the process there).
        for declared in [2u64 << 30, 1 << 40] {
            let started = Instant::now();
            assert_eq!(
                archive_listing(
                    Cursor::new(encoded_header_7z(declared, &[0u8; 10])),
                    "a.7z",
                    &small
                ),
                Err(ArchiveError::LimitExceeded),
                "declared {declared}"
            );
            assert!(started.elapsed() < Duration::from_secs(1));
        }
    }

    #[test]
    fn crafted_plain_7z_headers_are_refused_before_they_allocate() {
        let huge = 1u64 << 40;
        let mut many_coders = plain_header_with_folders(&[], 1);
        many_coders.extend(num(huge));
        let mut big_props = plain_header_with_folders(&[], 1);
        big_props.extend([1, 0x21, 0x21]);
        big_props.extend(num(huge));
        let many_folders = plain_header_with_folders(&[], huge);
        let mut many_pack_streams = vec![0x01, 0x04, 0x06, 0x00];
        many_pack_streams.extend(num(huge));
        let mut many_files = vec![0x01, 0x05];
        many_files.extend(num(huge));
        let mut many_substreams = plain_header_with_folders(&lzma2_folder(0x10), 1);
        many_substreams.extend([0x0C, 5, 0x00, 0x08, 0x0D]);
        many_substreams.extend(num(huge));
        let mut big_file_property = vec![0x01, 0x05, 1, 0x19];
        big_file_property.extend(num(huge));
        // a 16 MiB LZMA2 dictionary against a 1 MiB limit
        let big_lzma2 = plain_header_with_folders(&lzma2_folder(0x18), 1);
        // an LZMA dictionary of 1 GiB
        let mut big_lzma = plain_header_with_folders(&[], 1);
        big_lzma.extend([1, 0x23, 3, 1, 1, 5, 0x5D]);
        big_lzma.extend((1u32 << 30).to_le_bytes());
        let limits = limits_kb(1024);
        for (what, header) in [
            ("coders", many_coders),
            ("coder properties", big_props),
            ("folders", many_folders),
            ("pack streams", many_pack_streams),
            ("files", many_files),
            ("sub-streams", many_substreams),
            ("file property", big_file_property),
            ("lzma2 dictionary", big_lzma2),
            ("lzma dictionary", big_lzma),
        ] {
            assert_eq!(
                archive_listing(Cursor::new(sevenz_file(&[], &header)), "a.7z", &limits),
                Err(ArchiveError::LimitExceeded),
                "{what}"
            );
        }
    }

    #[test]
    fn a_file_count_that_would_reserve_more_than_the_byte_limit_is_refused() {
        // Files cost no header bytes without names, so a few KiB of zeros
        // inside an encoded header can declare millions of them.
        let limits = ArchiveLimits {
            max_bytes: 16 << 20,
            ..ArchiveLimits::default()
        };
        let zeros = vec![0u8; 12 << 20];
        let mut plain = vec![0x01, 0x05];
        plain.extend(num(zeros.len() as u64 - 100));
        plain.push(0x19);
        plain.extend(num(zeros.len() as u64 - 200));
        plain.extend(&zeros[..zeros.len() - 200]);
        plain.extend([0x00, 0x00]);
        let pack = lzma2(&plain);
        assert!(pack.len() < 1 << 20);
        assert_eq!(
            archive_listing(
                Cursor::new(encoded_header_7z(plain.len() as u64, &pack)),
                "a.7z",
                &limits
            ),
            Err(ArchiveError::LimitExceeded)
        );
    }

    /// `n` bytes of header past the point where a count is read, so the
    /// count fits the header but its reservation does not fit `max_bytes`.
    fn padded(mut header: Vec<u8>, n: usize) -> Vec<u8> {
        header.extend(vec![0u8; n]);
        header
    }

    #[test]
    fn a_count_that_fits_the_header_but_not_the_byte_limit_is_refused() {
        let limits = ArchiveLimits {
            max_bytes: 512,
            ..ArchiveLimits::default()
        };
        let mut files = vec![0x01, 0x05];
        files.extend(num(200));
        let folders = plain_header_with_folders(&[], 200);
        let mut coders = plain_header_with_folders(&[], 1);
        coders.extend(num(40));
        let mut pack = vec![0x01, 0x04, 0x06, 0x00];
        pack.extend(num(100));
        let mut subs = plain_header_with_folders(&lzma2_folder(0x10), 1);
        subs.extend([0x0C, 10, 0x00, 0x08, 0x0D]);
        subs.extend(num(100));
        // one complex coder with 40 input and 40 output streams
        let mut outs = plain_header_with_folders(&[], 1);
        outs.extend([1, 0x11, 0x04]);
        outs.extend(num(40));
        outs.extend(num(40));
        for (what, header) in [
            ("files", files),
            ("folders", folders),
            ("coders", coders),
            ("pack streams", pack),
            ("sub-streams", subs),
            ("output streams", outs),
        ] {
            assert_eq!(
                list_with(sevenz_file(&[], &padded(header, 150)), &limits),
                Err(ArchiveError::LimitExceeded),
                "{what}"
            );
        }
    }

    fn list_with(bytes: Vec<u8>, limits: &ArchiveLimits) -> Result<ArchiveListing, ArchiveError> {
        archive_listing(Cursor::new(bytes), "a.7z", limits)
    }

    #[test]
    fn counts_that_pass_per_folder_but_not_over_all_folders_are_refused() {
        // 63 coders that take no streams, and one that takes one
        let coders_folder = || {
            let mut f = vec![64];
            for _ in 0..63 {
                f.extend([0x10, 0, 0]);
            }
            f.push(0x00);
            f
        };
        // one coder taking 64 packed streams
        let packed_folder = || {
            let mut f = vec![1, 0x11, 0x04];
            f.extend(num(64));
            f.extend(num(1));
            f.extend(vec![0u8; 64]);
            f
        };
        type Folder = Box<dyn Fn() -> Vec<u8>>;
        let cases: [(&str, Folder, usize); 2] = [
            ("coders", Box::new(coders_folder), 64 * CODER_BYTES),
            ("packed streams", Box::new(packed_folder), 64 * STREAM_BYTES),
        ];
        for (what, folder, per_folder) in cases {
            let limits = ArchiveLimits {
                max_bytes: (per_folder * 3 / 2) as u64,
                ..ArchiveLimits::default()
            };
            let header = |n: u64| {
                let mut folders = Vec::new();
                for _ in 0..n {
                    folders.extend(folder());
                }
                padded(plain_header_with_folders(&folders, n), 100)
            };
            // one folder fits (and is then found incomplete), three do not
            assert_ne!(
                list_with(sevenz_file(&[], &header(1)), &limits),
                Err(ArchiveError::LimitExceeded),
                "{what}: one folder"
            );
            assert_eq!(
                list_with(sevenz_file(&[], &header(3)), &limits),
                Err(ArchiveError::LimitExceeded),
                "{what}: three folders"
            );
        }
    }

    #[test]
    fn a_folder_over_7zips_scan_caps_is_unsupported() {
        let mut coders = plain_header_with_folders(&[], 1);
        coders.push(65);
        coders.extend(vec![0x00; 65]);
        let mut streams = plain_header_with_folders(&[], 1);
        streams.extend([1, 0x11, 0x04]);
        streams.extend(num(1));
        streams.extend(num(65));
        let mut huge_streams = plain_header_with_folders(&[], 1);
        huge_streams.extend([1, 0x11, 0x04]);
        huge_streams.extend(num(1));
        huge_streams.extend(num(1 << 40));
        for (what, header) in [
            ("coders", coders),
            ("streams", streams),
            ("huge streams", huge_streams),
        ] {
            assert_eq!(
                list(sevenz_file(&[], &padded(header, 200)), "a.7z"),
                Err(ArchiveError::Unsupported),
                "{what}"
            );
        }
    }

    #[test]
    fn a_crc_bit_vector_with_padding_bits_set_still_lists() {
        // three pack streams; CRC bits 1,0,0 then five padding bits set
        let mut header = vec![0x01, 0x04, 0x06, 0x00, 3, 0x09, 0, 0, 0, 0x0A, 0, 0x9F];
        header.extend([0xAA; 4]);
        header.extend([0x00, 0x00, 0x00]);
        let l = list(sevenz_file(&[], &header), "a.7z").unwrap();
        assert!(l.entries.is_empty());
    }

    #[test]
    fn an_empty_name_property_is_corrupt() {
        let header = vec![0x01, 0x05, 1, 0x11, 0, 0x00, 0x00];
        assert_eq!(
            list(sevenz_file(&[], &header), "a.7z"),
            Err(ArchiveError::Corrupt)
        );
    }

    #[test]
    fn structurally_impossible_7z_headers_are_corrupt() {
        let truncated = plain_header_with_folders(&[], 1);
        let mut overflowing = plain_header_with_folders(&[], 1);
        // two coders of u64::MAX output streams each
        overflowing.push(2);
        for _ in 0..2 {
            overflowing.extend([0x11, 0x04]);
            overflowing.extend(num(1));
            overflowing.extend(num(u64::MAX));
        }
        // a complex coder with u64::MAX input streams, then a simple coder
        let mut in_overflow = plain_header_with_folders(&[], 1);
        in_overflow.push(2);
        in_overflow.extend([0x11, 0x04]);
        in_overflow.extend(num(u64::MAX));
        in_overflow.extend(num(1));
        in_overflow.extend([0x01, 0x04]);
        let unknown_property = vec![0x01, 0x42];
        for (what, header) in [
            ("truncated", truncated),
            ("overflow", overflowing),
            ("input overflow", in_overflow),
            ("unknown", unknown_property),
        ] {
            assert_eq!(
                list(sevenz_file(&[], &header), "a.7z"),
                Err(ArchiveError::Corrupt),
                "{what}"
            );
        }
    }

    #[test]
    fn an_encoded_header_that_lies_about_its_size_or_is_cut_short_is_corrupt() {
        let plain = [0x01, 0x00];
        let pack = lzma2(&plain);
        assert_eq!(
            list(encoded_header_7z(2, &pack), "a.7z").map(|l| l.entries.len()),
            Ok(0)
        );
        // decodes to more than declared
        assert_eq!(
            list(encoded_header_7z(1, &pack), "a.7z"),
            Err(ArchiveError::Corrupt)
        );
        // decodes to less than declared
        assert_eq!(
            list(encoded_header_7z(100, &pack), "a.7z"),
            Err(ArchiveError::Corrupt)
        );
        // cut short
        assert_eq!(
            list(encoded_header_7z(2, &pack[..pack.len() - 3]), "a.7z"),
            Err(ArchiveError::Corrupt)
        );
    }

    #[test]
    fn a_7z_with_an_encoded_header_lists_its_entries() {
        // many similar names make the writer compress the header
        let names: Vec<String> = (0..60)
            .map(|i| format!("some/long/dir/file_{i:03}.txt"))
            .collect();
        let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
        let bytes = sevenz_of(&files, None);
        // the next header starts with kEncodedHeader
        let next_offset = u64::from_le_bytes(bytes[12..20].try_into().unwrap()) as usize;
        assert_eq!(bytes[32 + next_offset], 0x17);
        let l = list(bytes, "a.7z").unwrap();
        assert_eq!(l.entries.len(), 60);
        assert_eq!(l.entries[59].name, "some/long/dir/file_059.txt");
        assert_eq!(l.entries[59].size, 1);
    }

    #[test]
    fn a_zip_directory_declaring_too_much_is_refused_before_it_is_parsed() {
        // 2 GiB of central directory claimed by the classic record
        let mut zip = zip_of(&FILES);
        let eocd = zip.len() - 22;
        zip[eocd + 12..eocd + 16].copy_from_slice(&0x7FFF_FFFFu32.to_le_bytes());
        assert_eq!(list(zip, "a.zip"), Err(ArchiveError::LimitExceeded));
        // a ZIP64 record claiming 2^40 entries
        let mut z = b"PK\x03\x04".to_vec();
        z.extend([0u8; 26]);
        let zip64_at = z.len() as u64;
        let mut record = b"PK\x06\x06".to_vec();
        record.extend(44u64.to_le_bytes());
        record.extend([45, 0, 45, 0]);
        record.extend([0u8; 8]);
        record.extend((1u64 << 40).to_le_bytes());
        record.extend((1u64 << 40).to_le_bytes());
        record.extend(46u64.to_le_bytes());
        record.extend(0u64.to_le_bytes());
        z.extend(record);
        z.extend(b"PK\x06\x07\0\0\0\0");
        z.extend(zip64_at.to_le_bytes());
        z.extend(1u32.to_le_bytes());
        z.extend(b"PK\x05\x06\0\0\0\0");
        z.extend([0xFF; 4]);
        z.extend([0xFF; 4]);
        z.extend([0xFF; 4]);
        z.extend([0, 0]);
        assert_eq!(list(z, "a.zip"), Err(ArchiveError::LimitExceeded));
    }

    #[test]
    fn a_zip_is_encrypted_when_any_entry_is_even_past_the_listed_ones() {
        use zip::unstable::write::FileOptionsExt;
        let plain = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for name in ["1", "2", "3"] {
            w.start_file(name, plain).unwrap();
            w.write_all(b"x").unwrap();
        }
        w.start_file("4", plain.with_deprecated_encryption(b"pw").unwrap())
            .unwrap();
        w.write_all(b"x").unwrap();
        let bytes = w.finish().unwrap().into_inner();
        let limits = ArchiveLimits {
            max_entries: 2,
            ..ArchiveLimits::default()
        };
        assert_eq!(
            archive_listing(Cursor::new(bytes), "a.zip", &limits),
            Err(ArchiveError::Encrypted)
        );
    }

    #[test]
    fn an_xz_needing_more_memory_than_allowed_is_a_limit_error() {
        let tar = tar_of(&FILES);
        let mut w =
            lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(6)).unwrap();
        w.write_all(&tar).unwrap();
        let bytes = w.finish().unwrap();
        let limits = ArchiveLimits {
            max_memory_kb: 1024,
            ..ArchiveLimits::default()
        };
        assert_eq!(
            archive_listing(Cursor::new(bytes.clone()), "a.tar.xz", &limits),
            Err(ArchiveError::LimitExceeded)
        );
        assert!(list(bytes, "a.tar.xz").is_ok());
    }
}
