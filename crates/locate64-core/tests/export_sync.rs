//! Export round trip: fixture tree + Rule set -> Export -> Chunks -> Synced
//! index -> Query -> Hits (`.scratch/export-sync/issues/01`).
use crate::common;
use common::*;
use locate64_core::{
    Accepted, ChunkFetcher, ChunkListSource, FetchError, Finished, SyncError, SyncEvent, SyncPlan,
    SyncReport, SyncState, collect_garbage,
};
use locate64_core::{
    AssembleError, ChunkHash, ChunkList, ChunkRef, ChunkStore, Chunker, ContentDefinedChunker,
    Databases, Direction, FoldedNames, Hit, Index, MemoryChunkStore, Order, Query, RuleSet,
    SearchContext, SearchOptions, SearchWarning, SortKey, SyncedIndex, SyncedSource,
    decompress_chunk, server_source_id,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Cuts every `size` bytes: many small Chunks for the round-trip tests.
struct FixedChunker(usize);

impl FixedChunker {
    fn new(size: usize) -> FixedChunker {
        FixedChunker(size)
    }
}

impl Chunker for FixedChunker {
    fn boundaries(&self, data: &[u8]) -> Vec<usize> {
        let mut ends: Vec<usize> = (1..=data.len() / self.0).map(|i| i * self.0).collect();
        if !data.len().is_multiple_of(self.0) {
            ends.push(data.len());
        }
        ends
    }
}

const CTX: SearchContext = SearchContext::utc(1_000_000);
const SERVER: &str = "https://nas.example";

fn source() -> SyncedSource {
    SyncedSource::new(SERVER, "home")
}

fn tree() -> Vec<locate64_core::Entry> {
    let mut entries = vec![
        dir("/r", 1),
        file("/r/top.bin", 1, 2),
        dir("/r/pub", 1),
        file("/r/pub/a.bin", 10, 2),
        dir("/r/pub/secret", 1),
        file("/r/pub/secret/s.bin", 1000, 2),
        dir("/r/team", 1),
        dir("/r/team/alice", 1),
        file("/r/team/alice/x.bin", 100, 2),
        dir("/r/team/bob", 1),
        file("/r/team/bob/hidden-bob-name.bin", 7777, 2),
    ];
    // flags, a birth time and a Link, so the round trip covers every column
    let mut hidden = file("/r/pub/.hidden.cfg", 3, 4);
    hidden.flags.hidden = true;
    hidden.btime = Some(1_234);
    let mut readonly = file("/r/pub/ro.txt", 4, 5);
    readonly.flags.readonly = true;
    readonly.flags.system = true;
    entries.extend([hidden, readonly, link("/r/pub/latest", 6)]);
    // enough Entries that the Export spans many Chunks
    for i in 0..400 {
        entries.push(file(&format!("/r/pub/bulk-{i:04}.dat"), i, i as i64));
    }
    entries
}

fn rules(allow: &[&str], deny: &[&str]) -> RuleSet {
    let mut r = RuleSet::new();
    for a in allow {
        r = r.allow(a).unwrap();
    }
    for d in deny {
        r = r.deny(d).unwrap();
    }
    r
}

fn sync_of(index: &Index, rules: &RuleSet) -> (SyncedIndex, MemoryChunkStore) {
    let export = index.export(rules).expect("export builds");
    let mut store = MemoryChunkStore::new();
    let list = export
        .chunk_into(&FixedChunker::new(512), &mut store)
        .expect("chunks");
    let synced = SyncedIndex::assemble(source(), &list, &store).expect("assembles");
    (synced, store)
}

fn search(index: &Index, text: &str, opts: &SearchOptions) -> Vec<Hit> {
    index.search_with_options(&Query::parse(text).unwrap(), &CTX, opts)
}

fn rows(hits: &[Hit]) -> Vec<(String, Option<u64>, Option<u64>)> {
    hits.iter()
        .map(|h| {
            (
                h.published_path().to_string(),
                h.folder_size(),
                h.entry_count(),
            )
        })
        .collect()
}

#[test]
fn synced_index_hits_equal_the_rule_set_filtered_view_for_the_same_queries() {
    let full = index_of(tree());
    for r in [
        rules(&["/"], &[]),
        rules(&["/r"], &["/r/pub/secret", "/r/team/bob"]),
        rules(&["/r/team/alice"], &[]),
    ] {
        let view = full.filtered(&r).unwrap().with_database("home");
        let (synced, _) = sync_of(&full, &r);
        for q in [
            "",
            "type:link",
            "ro.txt",
            "hidden",
            "bulk",
            "type:dir",
            "a.bin",
            "size:>500",
            "bulk-00 ext:dat",
        ] {
            for opts in [
                SearchOptions::default(),
                SearchOptions::new().order(Order::By(SortKey::Size, Direction::Descending)),
                SearchOptions::new().order(Order::By(SortKey::Modified, Direction::Ascending)),
            ] {
                let (got, want) = (search(synced.index(), q, &opts), search(&view, q, &opts));
                assert_eq!(rows(&got), rows(&want), "query {q:?}");
                assert_eq!(got, want, "query {q:?}");
            }
        }
    }
}

#[test]
fn folder_size_and_entry_counts_are_derived_on_load_and_match_the_filtered_view() {
    let full = index_of(tree());
    let r = rules(&["/r"], &["/r/pub/secret", "/r/team/bob"]);
    let (synced, _) = sync_of(&full, &r);
    let dirs = search(synced.index(), "type:dir", &SearchOptions::default());
    let pub_dir = dirs
        .iter()
        .find(|h| h.published_path() == "/r/pub")
        .unwrap();
    assert_eq!(
        pub_dir.folder_size(),
        Some(10 + 7 + (0..400u64).sum::<u64>())
    );
    assert_eq!(pub_dir.entry_count(), Some(404));
    // the unrestricted total differs: the restriction is reflected
    let full_dirs = search(&full, "type:dir", &SearchOptions::default());
    let full_pub = full_dirs
        .iter()
        .find(|h| h.published_path() == "/r/pub")
        .unwrap();
    assert_eq!(
        full_pub.folder_size(),
        Some(pub_dir.folder_size().unwrap() + 1000)
    );
}

fn plain(list: &ChunkList, store: &MemoryChunkStore) -> Vec<u8> {
    list.main()
        .iter()
        .flat_map(|c| decompress_chunk(&store.get(&c.hash).unwrap().unwrap(), c.len).unwrap())
        .collect()
}

fn occurs(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn chunked(index: &Index, r: &RuleSet) -> (ChunkList, MemoryChunkStore) {
    let mut store = MemoryChunkStore::new();
    let list = index
        .export(r)
        .unwrap()
        .chunk_into(&FixedChunker::new(512), &mut store)
        .unwrap();
    (list, store)
}

#[test]
fn an_export_carries_no_folder_size_in_any_chunk() {
    let (a, b, c) = (
        0x1111_2222_3333_4444u64,
        0x0123_4567_89AB_CDEFu64,
        0x0A0B_0C0D_0E0F_1011u64,
    );
    let full = index_of([
        dir("/d", 1),
        file("/d/a.bin", a, 2),
        dir("/d/sub", 3),
        file("/d/sub/b.bin", b, 4),
        file("/d/sub/c.bin", c, 4),
    ]);
    let all = rules(&["/"], &[]);
    let (list, store) = chunked(&full, &all);
    let bytes = plain(&list, &store);
    let view = full.filtered(&all).unwrap();
    let dirs = search(&view, "type:dir", &SearchOptions::default());
    assert_eq!(dirs.len(), 2);
    for d in dirs {
        let total = d.folder_size().unwrap();
        assert!(total == a + b + c || total == b + c, "{total}");
        assert!(
            !occurs(&bytes, &total.to_le_bytes()),
            "{}",
            d.published_path()
        );
    }
    // sanity: a file's own size is in there
    for n in [a, b, c] {
        assert!(occurs(&bytes, &n.to_le_bytes()));
    }
}

#[test]
fn a_restricted_rule_set_leaks_nothing_hidden_into_any_chunk() {
    let (mt_root, mt_secret) = (0x5151_5151_5151_5151i64, 0x3C3C_3C3C_3C3C_3C3Ci64);
    let (sz_secret, sz_bob) = (0x0BAD_F00D_DEAD_BEEFu64, 0x7E57_7E57_7E57_7E57u64);
    let mut entries = tree();
    entries.retain(|e| {
        !matches!(
            e.published_path.as_str(),
            "/r" | "/r/pub/secret" | "/r/pub/secret/s.bin" | "/r/team/bob/hidden-bob-name.bin"
        )
    });
    entries.push(dir("/r", mt_root));
    entries.push(dir("/r/pub/secret", mt_secret));
    entries.push(file("/r/pub/secret/s.bin", sz_secret, 9));
    entries.push(file("/r/team/bob/hidden-bob-name.bin", sz_bob, 9));
    let full = index_of(entries);
    let unrestricted_pub = full
        .search(&Query::parse("type:dir").unwrap())
        .iter()
        .find(|h| h.published_path() == "/r/pub")
        .and_then(|h| h.folder_size())
        .unwrap();
    let r = rules(&["/r/pub"], &["/r/pub/secret"]);
    let (list, store) = chunked(&full, &r);
    assert!(list.main().len() > 5, "the Export spans several Chunks");
    let bytes = plain(&list, &store);
    let text = String::from_utf8_lossy(&bytes).into_owned();
    for hidden in [
        "secret",
        "s.bin",
        "hidden-bob-name",
        "bob",
        "alice",
        "team",
        "top.bin",
    ] {
        assert!(!text.contains(hidden), "{hidden} leaked");
    }
    assert!(text.contains("a.bin"));
    for n in [
        mt_root as u64,
        mt_secret as u64,
        sz_secret,
        sz_bob,
        unrestricted_pub,
    ] {
        assert!(!occurs(&bytes, &n.to_le_bytes()), "{n:#x} leaked");
    }
    let synced = SyncedIndex::assemble(source(), &list, &store).unwrap();
    assert!(synced.index().find("/r").is_none());
    assert!(synced.index().find("/r/pub").is_some());
}

#[test]
fn an_unsupported_filtered_index_bytesmat_is_refused_from_the_list_before_any_chunk_is_read() {
    let full = index_of(tree());
    let (list, _) = chunked(&full, &rules(&["/"], &[]));
    let mut header = list.header().clone();
    header.format_version += 1;
    let future = ChunkList::new(header, list.main().to_vec());
    assert!(matches!(
        future.check_supported(),
        Err(AssembleError::UnsupportedFormat { .. })
    ));
    // an empty store has none of the Chunks: still the format error, not a missing Chunk
    let empty = MemoryChunkStore::new();
    assert!(matches!(
        SyncedIndex::assemble(source(), &future, &empty),
        Err(AssembleError::UnsupportedFormat { .. })
    ));
}

#[test]
fn adding_one_file_in_the_middle_leaves_every_later_entry_byte_identical() {
    let all = rules(&["/"], &[]);
    let before = index_of(tree()).export(&all).unwrap();
    let mut grown = tree();
    grown.push(file("/r/pub/bulk-0200-new.dat", 77, 5));
    let after = index_of(grown).export(&all).unwrap();
    let (b, a) = (
        &before.main()[before.header_len()..],
        &after.main()[after.header_len()..],
    );
    let inserted = a.len() - b.len();
    assert!(inserted > 0 && inserted < 64, "{inserted}");
    let prefix = b.iter().zip(a).take_while(|(x, y)| x == y).count();
    assert!(
        prefix > b.len() / 3,
        "the change is in the middle: {prefix}"
    );
    // everything after the new record, parent and name fields included, is untouched
    assert_eq!(&b[prefix..], &a[prefix + inserted..]);
}

#[test]
fn chunking_is_deterministic_and_the_header_describes_the_export() {
    let full = index_of(tree());
    let all = rules(&["/"], &[]);
    let list = |r: &RuleSet| chunked(&full, r).0;
    assert_eq!(list(&all), list(&all));
    assert_eq!(list(&all), list(&rules(&["/", "/r"], &[])));
    let l = list(&rules(&["/r/team/alice"], &[]));
    assert_eq!(l.header().entry_count, 2);
    assert_eq!(l.header().index_version, full.version());
    assert!(l.export_size() > 0);
}

#[test]
fn a_synced_index_keeps_its_database_name_and_has_a_source_identity_of_its_own() {
    let local = index_of(tree());
    let (list, store) = chunked(&local, &rules(&["/r/pub"], &["/r/pub/secret"]));
    let synced = SyncedIndex::assemble(
        SyncedSource::new("HTTPS://NAS.example/", "home"),
        &list,
        &store,
    )
    .unwrap();
    assert_eq!(synced.source().server(), "https://nas.example");
    assert_eq!(synced.source().database(), "home");
    assert_eq!(synced.source().id(), server_source_id(SERVER, "home"));
    let dbs = Databases::new()
        .with_index("home", local)
        .with_synced_index(&synced);
    let q = |text: &str| {
        dbs.search(
            &Query::parse(text).unwrap(),
            &CTX,
            &SearchOptions::default(),
        )
        .unwrap()
    };
    // `db:home` matches the Synced index like the Server Database it was synced from
    let res = q("a.bin");
    assert_eq!(res.hits.len(), 2);
    assert!(res.hits.iter().all(|h| h.database() == Some("home")));
    assert_eq!(q("db:home a.bin").hits.len(), 2);
    // `source:` tells them apart
    assert_eq!(q("source:local a.bin").hits.len(), 1);
    let only = q("source:home@https://nas.example a.bin");
    assert_eq!(only.hits.len(), 1);
    assert!(only.warnings.is_empty());
    let none = q("source:other@https://elsewhere a.bin");
    assert!(none.hits.is_empty());
    assert!(matches!(
        none.warnings[..],
        [SearchWarning::SourceUnavailable { .. }]
    ));
}

#[test]
fn a_chunk_whose_bytes_do_not_match_its_hash_is_refused() {
    let full = index_of(tree());
    let (list, mut store) = chunked(&full, &rules(&["/"], &[]));
    let victim = list.main()[1].hash;
    let other = list
        .main()
        .iter()
        .map(|c| c.hash)
        .find(|h| *h != victim)
        .unwrap();
    let swapped = store.get(&other).unwrap().unwrap();
    store.put(victim, swapped).unwrap();
    assert!(SyncedIndex::assemble(source(), &list, &store).is_err());
    store.delete(&victim).unwrap();
    assert!(matches!(
        SyncedIndex::assemble(source(), &list, &store),
        Err(AssembleError::MissingChunk(_))
    ));
}

#[test]
fn a_chunk_larger_than_its_listed_length_is_rejected_while_decompressing() {
    let full = index_of(tree());
    let (list, store) = chunked(&full, &rules(&["/"], &[]));
    let first = list.main()[0];
    let stored = store.get(&first.hash).unwrap().unwrap();
    assert!(decompress_chunk(&stored, first.len).is_ok());
    assert!(decompress_chunk(&stored, first.len - 1).is_err());
    let mut refs = list.main().to_vec();
    refs[0] = ChunkRef {
        len: first.len - 1,
        ..first
    };
    let lying = ChunkList::new(list.header().clone(), refs);
    assert!(matches!(
        SyncedIndex::assemble(source(), &lying, &store),
        Err(AssembleError::CorruptChunk(_))
    ));
}

#[test]
fn folded_names_are_derived_on_load_so_accent_folding_still_matches() {
    let full = Index::load(bytes_of(
        [dir("/r", 1), file("/r/Caf\u{e9}.txt", 5, 2)],
        Some("und-t-und-latn-d0-ascii"),
    ))
    .unwrap();
    let (list, store) = chunked(&full, &rules(&["/"], &[]));
    assert_eq!(
        list.header().transform_id.as_deref(),
        Some("und-t-und-latn-d0-ascii")
    );
    let synced = SyncedIndex::assemble(source(), &list, &store).unwrap();
    let hits = search(synced.index(), "cafe", &SearchOptions::default());
    assert_eq!(paths(&hits), ["/r/Caf\u{e9}.txt"]);
}

#[test]
fn a_custom_chunker_can_replace_the_fixed_one() {
    struct Halves;
    impl Chunker for Halves {
        fn boundaries(&self, data: &[u8]) -> Vec<usize> {
            vec![data.len() / 2, data.len()]
        }
    }
    let full = index_of(tree());
    let mut store = MemoryChunkStore::new();
    let list = full
        .export(&rules(&["/"], &[]))
        .unwrap()
        .chunk_into(&Halves, &mut store)
        .unwrap();
    assert_eq!(list.main().len(), 2);
    assert!(SyncedIndex::assemble(source(), &list, &store).is_ok());
}

#[test]
fn a_restricted_view_of_a_synced_index_keeps_its_source() {
    let full = index_of(tree());
    let (synced, _) = sync_of(&full, &rules(&["/"], &[]));
    let view = synced.index().filtered(&rules(&["/r/pub"], &[])).unwrap();
    assert_eq!(view.database(), Some("home"));
    assert_eq!(view.source(), Some(&source().id()));
    let dbs = Databases::new().with_shared_index(std::sync::Arc::new(view));
    let res = dbs
        .search(
            &Query::parse("source:home@https://nas.example a.bin").unwrap(),
            &CTX,
            &SearchOptions::default(),
        )
        .unwrap();
    assert_eq!(res.hits.len(), 1);
    assert!(res.warnings.is_empty());
}

// ---- content-defined chunking (`.scratch/export-sync/issues/02`) ----

/// Deterministic pseudo-random bytes (splitmix64), so a test needs no RNG crate.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed;
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        out.extend_from_slice(&(z ^ (z >> 31)).to_le_bytes());
    }
    out.truncate(len);
    out
}

fn sizes(ends: &[usize]) -> Vec<usize> {
    let mut start = 0;
    ends.iter()
        .map(|&e| {
            let n = e - start;
            start = e;
            n
        })
        .collect()
}

#[test]
fn chunk_sizes_stay_within_the_minimum_and_the_maximum() {
    let cdc = ContentDefinedChunker::default();
    let (min, max) = (cdc.min_size(), cdc.max_size());
    assert!(
        min < ContentDefinedChunker::DEFAULT_TARGET && ContentDefinedChunker::DEFAULT_TARGET < max
    );
    let data = noise(6 * 1024 * 1024, 1);
    let ends = cdc.boundaries(&data);
    assert_eq!(*ends.last().unwrap(), data.len());
    assert!(ends.windows(2).all(|w| w[0] < w[1]));
    let s = sizes(&ends);
    let (last, body) = s.split_last().unwrap();
    assert!(body.iter().all(|&n| (min..=max).contains(&n)), "{body:?}");
    assert!(*last <= max);
    // about 64 KiB on average (normalized chunking keeps it near the target)
    let mean = data.len() / s.len();
    assert!((40 * 1024..100 * 1024).contains(&mean), "mean {mean}");
    // a run of one repeated byte has no cut point before the maximum, so the maximum cuts it
    let flat = vec![7u8; 3 * max + 5];
    let s = sizes(&cdc.boundaries(&flat));
    assert_eq!(s, [max, max, max, 5]);
}

#[test]
fn empty_and_short_input_make_no_or_one_chunk() {
    let cdc = ContentDefinedChunker::default();
    assert!(cdc.boundaries(&[]).is_empty());
    assert_eq!(cdc.boundaries(&noise(10, 2)), [10]);
}

#[test]
fn the_same_bytes_always_cut_at_the_same_places() {
    let data = noise(1 << 20, 3);
    let a = ContentDefinedChunker::default().boundaries(&data);
    assert_eq!(a, ContentDefinedChunker::default().boundaries(&data));
    assert!(a.len() > 5);
}

#[test]
fn inserting_bytes_moves_the_cuts_only_near_the_insertion() {
    let cdc = ContentDefinedChunker::new(256, 1024, 4096);
    let data = noise(400_000, 4);
    let mut edited = data[..200_000].to_vec();
    edited.extend_from_slice(&noise(37, 5));
    edited.extend_from_slice(&data[200_000..]);
    let chunks = |d: &[u8]| -> Vec<Vec<u8>> {
        let mut start = 0;
        cdc.boundaries(d)
            .into_iter()
            .map(|e| {
                let c = d[start..e].to_vec();
                start = e;
                c
            })
            .collect()
    };
    let (a, b) = (chunks(&data), chunks(&edited));
    let new = b.iter().filter(|c| !a.contains(c)).count();
    assert!(a.len() > 300, "{}", a.len());
    // the chunk holding the insertion changes, and the next may re-sync late
    assert!((1..=3).contains(&new), "{new} new chunks of {}", b.len());
}

/// A realistic Export: `dirs` folders of `per` Entries each, names and numbers
/// from a fixed generator.
fn big_tree(dirs: usize, per: usize) -> Vec<locate64_core::Entry> {
    let random = noise(dirs * per * 16, 7);
    let mut entries = vec![dir("/srv", 1)];
    for d in 0..dirs {
        entries.push(dir(&format!("/srv/project-{d:03}"), 100 + d as i64));
        entries.push(dir(&format!("/srv/project-{d:03}/src"), 100 + d as i64));
        for f in 0..per {
            let n = &random[(d * per + f) * 16..][..16];
            let size = u64::from_le_bytes(n[..8].try_into().unwrap()) % 5_000_000;
            let mtime = 1_600_000_000
                + i64::from(u32::from_le_bytes(n[8..12].try_into().unwrap()) % 100_000_000);
            entries.push(file(
                &format!(
                    "/srv/project-{d:03}/src/module-{f:04}-{:04x}.rs",
                    u16::from_le_bytes(n[12..14].try_into().unwrap())
                ),
                size,
                mtime,
            ));
        }
    }
    entries
}

/// A chunker with ~1 KiB Chunks, so an Export of a few thousand Entries (about
/// 300 KiB) spans well over a hundred of them, as a much bigger Export spans many
/// 64 KiB ones.
fn small_cdc() -> ContentDefinedChunker {
    ContentDefinedChunker::new(256, 1024, 4096)
}

fn list_of(entries: Vec<locate64_core::Entry>, cdc: &ContentDefinedChunker) -> ChunkList {
    let mut store = MemoryChunkStore::new();
    index_of(entries)
        .export(&rules(&["/"], &[]))
        .unwrap()
        .chunk_into(cdc, &mut store)
        .unwrap()
}

/// The Chunks of `after` that `before` does not have: what a client that holds
/// `before` has to download.
fn new_chunks(before: &ChunkList, after: &ChunkList) -> usize {
    after
        .main()
        .iter()
        .filter(|c| !before.main().iter().any(|b| b.hash == c.hash))
        .count()
}

#[test]
fn one_added_file_one_touched_mtime_and_one_in_place_rename_each_change_a_few_chunks() {
    let cdc = small_cdc();
    let base = big_tree(40, 100);
    assert_eq!(base.len(), 1 + 40 * 102);
    let before = list_of(base.clone(), &cdc);
    assert!(before.main().len() > 100, "{}", before.main().len());
    assert_eq!(before, list_of(base.clone(), &cdc));

    // Bound: an edit changes the bytes of one or two records (< 100 bytes), so
    // the Chunk holding it is new, and the cut point after it may fall in a
    // different place, which makes at most the next Chunk new: 3 is generous
    // slack for the min-size skip. A fixed chunker would change most of the ~170 here.
    const BOUND: usize = 3;

    let mut added = base.clone();
    added.push(file(
        "/srv/project-020/src/module-0050-zzzz.rs",
        123,
        1_650_000_000,
    ));
    let added_list = list_of(added, &cdc);
    assert_eq!(added_list.header().entry_count, 1 + 40 * 102 + 1);
    assert!(new_chunks(&before, &added_list) <= BOUND);
    assert!(new_chunks(&before, &added_list) >= 1);

    let mut touched = base.clone();
    let i = touched
        .iter()
        .position(|e| {
            e.published_path
                .starts_with("/srv/project-030/src/module-0040")
        })
        .unwrap();
    touched[i].mtime += 1;
    let touched_list = list_of(touched, &cdc);
    assert!((1..=BOUND).contains(&new_chunks(&before, &touched_list)));

    // a rename that keeps the folder's place in path order rewrites one record
    let renamed: Vec<_> = base
        .iter()
        .cloned()
        .map(|mut e| {
            if e.published_path == "/srv/project-010/src" {
                e.published_path = "/srv/project-010/srd".into();
            } else if let Some(rest) = e.published_path.strip_prefix("/srv/project-010/src/") {
                e.published_path = format!("/srv/project-010/srd/{rest}");
            }
            e
        })
        .collect();
    let renamed_list = list_of(renamed, &cdc);
    assert!((1..=BOUND).contains(&new_chunks(&before, &renamed_list)));
}

#[test]
fn renaming_a_deep_folder_to_another_place_changes_only_chunks_near_its_two_ends() {
    let cdc = small_cdc();
    let mut base = big_tree(40, 100);
    // a deep folder of 30 Entries (about 2 KiB of records)
    base.push(dir("/srv/project-005/src/deep", 5));
    base.push(dir("/srv/project-005/src/deep/er", 5));
    for i in 0..28 {
        base.push(file(
            &format!("/srv/project-005/src/deep/er/leaf-{i:02}.txt"),
            i,
            9,
        ));
    }
    let before = list_of(base.clone(), &cdc);
    // renamed so that it sorts into another project: the subtree leaves one place and enters another
    let moved: Vec<_> = base
        .iter()
        .cloned()
        .map(|mut e| {
            if let Some(rest) = e.published_path.strip_prefix("/srv/project-005/src/deep") {
                e.published_path = format!("/srv/project-035/src/deep{rest}");
            }
            e
        })
        .collect();
    let after = list_of(moved, &cdc);
    // Bound: the removal site is 1 new Chunk (+1 re-sync); the arrival is the
    // subtree's ~2 KiB, about 2 Chunks of 1 KiB plus the 2 around it; 8 covers
    // both ends. A rewrite of the Export would be ~170.
    let n = new_chunks(&before, &after);
    assert!(
        (2..=8).contains(&n),
        "{n} new chunks of {}",
        after.main().len()
    );
}

#[test]
fn the_export_size_is_the_sum_of_the_compressed_lengths_of_its_chunks() {
    let mut store = MemoryChunkStore::new();
    let list = index_of(big_tree(10, 100))
        .export(&rules(&["/"], &[]))
        .unwrap()
        .chunk_into(&small_cdc(), &mut store)
        .unwrap();
    let listed: u64 = list.main().iter().map(|c| c.compressed_len).sum();
    assert_eq!(list.export_size(), listed);
    let stored: u64 = list
        .main()
        .iter()
        .map(|c| store.get(&c.hash).unwrap().unwrap().len() as u64)
        .sum();
    assert_eq!(list.export_size(), stored);
    let plain: u64 = list.main().iter().map(|c| c.len).sum();
    assert!(list.export_size() < plain);
}

#[test]
fn chunk_is_chunk_into_the_default_content_defined_chunker_and_its_list_assembles() {
    let full = index_of(tree());
    let mut store = MemoryChunkStore::new();
    let list = full
        .export(&rules(&["/"], &[]))
        .unwrap()
        .chunk(&mut store)
        .unwrap();
    assert!(!list.main().is_empty());
    assert!(SyncedIndex::assemble(source(), &list, &store).is_ok());
    let again = full
        .export(&rules(&["/"], &[]))
        .unwrap()
        .chunk_into(
            &ContentDefinedChunker::default(),
            &mut MemoryChunkStore::new(),
        )
        .unwrap();
    assert_eq!(list, again);
}

#[test]
fn two_rule_sets_with_identical_rules_yield_the_same_default_chunk_list() {
    let full = index_of(big_tree(10, 100));
    let list = |r: &RuleSet| {
        full.export(r)
            .unwrap()
            .chunk(&mut MemoryChunkStore::new())
            .unwrap()
    };
    let (a, b) = (
        rules(&["/srv"], &["/srv/project-003"]),
        rules(&["/srv"], &["/srv/project-003"]),
    );
    assert_eq!(list(&a), list(&b));
    assert_ne!(list(&a), list(&rules(&["/srv"], &[])));
}

#[test]
fn an_insertion_at_the_default_settings_changes_one_to_three_chunks() {
    let cdc = ContentDefinedChunker::default();
    let data = noise(8 * 1024 * 1024, 8);
    let mid = data.len() / 2;
    let mut edited = data[..mid].to_vec();
    edited.extend_from_slice(&noise(37, 9));
    edited.extend_from_slice(&data[mid..]);
    let hashes = |d: &[u8]| -> Vec<ChunkHash> {
        let mut start = 0;
        cdc.boundaries(d)
            .into_iter()
            .map(|e| {
                let h = ChunkHash::of(&d[start..e]);
                start = e;
                h
            })
            .collect()
    };
    let (a, b) = (hashes(&data), hashes(&edited));
    assert!(a.len() > 60, "{}", a.len());
    let new = b.iter().filter(|h| !a.contains(h)).count();
    assert!((1..=3).contains(&new), "{new} new chunks of {}", b.len());
}

// wasm32 parity. This file also runs under wasm32-wasip1 (`.github/workflows/ci.yml`),
// so these pins are what the wasm build must reproduce: cut points, BLAKE3 hashes and
// ruzstd compressed lengths. To regenerate after an Export-format or ruzstd change
// (either changes the list, legitimately), run this test natively, read the
// `left` value of the failing assertions and review why they moved.
const PARITY_CHUNKS: usize = 8;
const PARITY_LIST_DIGEST: &str = "c4d0254ac1e6e07669ccaed5c8ccc7cb1aa8f753fdff7480199ac7707a39a2f4";

#[test]
fn the_chunk_list_of_a_generated_export_is_the_same_on_every_platform() {
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    let mut entries = vec![dir("/srv", 1)];
    for d in 0..60 {
        entries.push(dir(&format!("/srv/project-{d:03}"), 1));
        for f in 0..200 {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let a = state;
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let b = state;
            entries.push(file(
                &format!(
                    "/srv/project-{d:03}/file-{f:04}-{:05x}.dat",
                    (a >> 20) & 0xfffff
                ),
                a >> 40,
                1_600_000_000 + ((b >> 30) % 100_000_000) as i64,
            ));
        }
    }
    let list = index_of(entries)
        .export(&rules(&["/"], &[]))
        .unwrap()
        .chunk(&mut MemoryChunkStore::new())
        .unwrap();
    let mut text = String::new();
    for c in list.main() {
        text.push_str(&format!("{} {} {}\n", c.hash, c.len, c.compressed_len));
    }
    text.push_str(&format!("export size {}\n", list.export_size()));
    assert_eq!(list.main().len(), PARITY_CHUNKS, "{text}");
    assert_eq!(
        ChunkHash::of(text.as_bytes()).to_hex(),
        PARITY_LIST_DIGEST,
        "{text}"
    );
}

// ---- Folded-name stream (`.scratch/export-sync/issues/03`) ----

const ASCII: &str = "und-t-und-latn-d0-ascii";
const HWIDTH: &str = "und-t-d0-hwidth";

fn accented_tree() -> Vec<locate64_core::Entry> {
    let mut entries = vec![
        dir("/r", 1),
        file("/r/Caf\u{e9}.txt", 5, 2),
        dir("/r/\u{dc}ber", 1),
        file("/r/\u{dc}ber/Stra\u{df}e.txt", 6, 3),
        file("/r/plain.txt", 7, 4),
        dir("/r/hidden", 1),
        file("/r/hidden/R\u{e9}sum\u{e9}.doc", 8, 5),
        dir("/d\u{e9}p\u{f4}t", 1),
        file("/d\u{e9}p\u{f4}t/na\u{ef}ve.txt", 9, 6),
    ];
    for i in 0..300 {
        entries.push(file(&format!("/r/\u{e9}t\u{e9}-{i:04}.dat"), i, i as i64));
    }
    entries
}

fn transformed(entries: Vec<locate64_core::Entry>, id: &str) -> Index {
    Index::load(bytes_of(entries, Some(id))).unwrap()
}

#[test]
fn with_the_stream_accent_folded_matches_equal_the_filtered_views() {
    let full = transformed(accented_tree(), ASCII);
    for r in [
        rules(&["/"], &[]),
        rules(&["/r"], &["/r/hidden"]),
        rules(&["/d\u{e9}p\u{f4}t"], &[]),
    ] {
        let view = full.filtered(&r).unwrap().with_database("home");
        let (list, store) = chunked(&full, &r);
        assert!(list.folded().is_some_and(|f| !f.is_empty()));
        let synced = SyncedIndex::assemble(source(), &list, &store).unwrap();
        assert!(!synced.folded_names_not_synced());
        assert_eq!(synced.index().transform_id(), Some(ASCII));
        for q in [
            "cafe",
            "uber",
            "strasse",
            "resume",
            "depot",
            "naive",
            "ete-00",
            "cafe fold:off",
            "caf\u{e9}",
            "plain",
            "type:dir",
            "",
        ] {
            for opts in [
                SearchOptions::default(),
                SearchOptions::new().order(Order::By(SortKey::Size, Direction::Descending)),
            ] {
                let (got, want) = (search(synced.index(), q, &opts), search(&view, q, &opts));
                assert_eq!(got, want, "query {q:?}");
            }
        }
    }
    let (list, store) = chunked(&full, &rules(&["/"], &[]));
    let synced = SyncedIndex::assemble(source(), &list, &store).unwrap();
    assert_eq!(
        paths(&search(synced.index(), "cafe", &SearchOptions::default())),
        ["/r/Caf\u{e9}.txt"]
    );
}

#[test]
fn without_the_stream_queries_behave_as_fold_off_and_the_source_says_so() {
    let full = transformed(accented_tree(), ASCII);
    let r = rules(&["/"], &[]);
    let view = full.filtered(&r).unwrap().with_database("home");
    let (list, store) = chunked(&full, &r);
    let synced = SyncedIndex::assemble_with(source(), &list, &store, FoldedNames::Skip).unwrap();
    assert!(synced.folded_names_not_synced());
    assert_eq!(synced.index().transform_id(), None);
    // the header still names the Transform of the Database
    assert_eq!(synced.header().transform_id.as_deref(), Some(ASCII));
    let opts = SearchOptions::default();
    for q in ["cafe", "uber", "caf\u{e9}", "Caf\u{e9}", "plain", "ete", ""] {
        let off = format!("{q} fold:off");
        assert_eq!(
            search(synced.index(), q, &opts),
            search(&view, &off, &opts),
            "query {q:?}"
        );
    }
    assert!(search(synced.index(), "cafe", &opts).is_empty());
    assert_eq!(
        paths(&search(synced.index(), "caf\u{e9}", &opts)),
        ["/r/Caf\u{e9}.txt"]
    );
    // fewer bytes to download
    let folded_bytes: u64 = list
        .folded()
        .unwrap()
        .iter()
        .map(|c| c.compressed_len)
        .sum();
    assert!(folded_bytes > 0);
    assert_eq!(list.export_size(), list.main_size() + folded_bytes);
}

#[test]
fn skipping_the_stream_needs_no_chunk_of_it_in_the_store() {
    let full = transformed(accented_tree(), ASCII);
    let (list, mut store) = chunked(&full, &rules(&["/"], &[]));
    let main_hashes: Vec<ChunkHash> = list.main().iter().map(|c| c.hash).collect();
    for c in list.folded().unwrap() {
        if !main_hashes.contains(&c.hash) {
            store.delete(&c.hash).unwrap();
        }
    }
    assert!(matches!(
        SyncedIndex::assemble(source(), &list, &store),
        Err(AssembleError::MissingChunk(_))
    ));
    assert!(SyncedIndex::assemble_with(source(), &list, &store, FoldedNames::Skip).is_ok());
}

#[test]
fn a_database_without_a_transform_has_no_folded_name_stream() {
    let full = index_of(accented_tree());
    let (list, store) = chunked(&full, &rules(&["/"], &[]));
    assert!(list.folded().is_none());
    assert_eq!(list.header().transform_id, None);
    let synced = SyncedIndex::assemble(source(), &list, &store).unwrap();
    assert!(!synced.folded_names_not_synced());
    let skipped = SyncedIndex::assemble_with(source(), &list, &store, FoldedNames::Skip).unwrap();
    assert!(!skipped.folded_names_not_synced());
}

#[test]
fn a_restricted_rule_set_leaks_no_hidden_folded_name_into_the_stream() {
    let full = transformed(accented_tree(), ASCII);
    let r = rules(&["/r"], &["/r/hidden"]);
    let (list, store) = chunked(&full, &r);
    let bytes: Vec<u8> = list
        .folded()
        .unwrap()
        .iter()
        .flat_map(|c| decompress_chunk(&store.get(&c.hash).unwrap().unwrap(), c.len).unwrap())
        .collect();
    assert!(occurs(&bytes, b"Cafe"));
    for hidden in ["Resume", "naive", "depot"] {
        assert!(!occurs(&bytes, hidden.as_bytes()), "{hidden}");
    }
}

#[test]
fn a_folded_stream_of_another_export_is_refused_not_applied() {
    let r = rules(&["/"], &[]);
    let full = transformed(accented_tree(), ASCII);
    let (list, store) = chunked(&full, &r);
    let swap = |other: &ChunkList| {
        ChunkList::new(list.header().clone(), list.main().to_vec())
            .with_folded(other.folded().unwrap().to_vec())
    };
    let mut store = store;

    // wrong Entry count
    let mut fewer = accented_tree();
    fewer.truncate(fewer.len() - 10);
    let (other, other_store) = chunked(&transformed(fewer, ASCII), &r);
    copy_chunks(&other, &other_store, &mut store);
    assert!(matches!(
        SyncedIndex::assemble(source(), &swap(&other), &store),
        Err(AssembleError::HeaderMismatch)
    ));

    // wrong Transform ID, same Entries
    let (other, other_store) = chunked(&transformed(accented_tree(), HWIDTH), &r);
    copy_chunks(&other, &other_store, &mut store);
    assert!(matches!(
        SyncedIndex::assemble(source(), &swap(&other), &store),
        Err(AssembleError::HeaderMismatch)
    ));

    // wrong Index version
    let versioned = {
        let mut b = locate64_core::IndexBuilder::new()
            .version(99)
            .transform_id(ASCII);
        accented_tree().into_iter().for_each(|e| b.add(e));
        Index::load(b.build().unwrap()).unwrap()
    };
    let (other, other_store) = chunked(&versioned, &r);
    copy_chunks(&other, &other_store, &mut store);
    assert!(matches!(
        SyncedIndex::assemble(source(), &swap(&other), &store),
        Err(AssembleError::HeaderMismatch)
    ));

    // the main stream used as the folded stream
    let as_folded = ChunkList::new(list.header().clone(), list.main().to_vec())
        .with_folded(list.main().to_vec());
    assert!(SyncedIndex::assemble(source(), &as_folded, &store).is_err());
}

fn copy_chunks(from: &ChunkList, from_store: &MemoryChunkStore, to: &mut MemoryChunkStore) {
    for c in from.main().iter().chain(from.folded().unwrap_or(&[])) {
        to.put(c.hash, from_store.get(&c.hash).unwrap().unwrap())
            .unwrap();
    }
}

#[test]
fn a_folded_stream_on_a_list_without_a_transform_is_refused() {
    let r = rules(&["/"], &[]);
    let with = transformed(accented_tree(), ASCII);
    let (folded_list, mut store) = chunked(&with, &r);
    let (plain_list, plain_store) = chunked(&index_of(accented_tree()), &r);
    copy_chunks(&plain_list, &plain_store, &mut store);
    let forged = ChunkList::new(plain_list.header().clone(), plain_list.main().to_vec())
        .with_folded(folded_list.folded().unwrap().to_vec());
    for include in [FoldedNames::Include, FoldedNames::Skip] {
        assert!(matches!(
            SyncedIndex::assemble_with(source(), &forged, &store, include),
            Err(AssembleError::BadExport(_))
        ));
    }
}

#[test]
fn a_list_with_a_transform_but_no_folded_stream_is_refused_unless_skipping() {
    let r = rules(&["/"], &[]);
    let full = transformed(accented_tree(), ASCII);
    let (list, store) = chunked(&full, &r);
    let bare = ChunkList::new(list.header().clone(), list.main().to_vec());
    assert!(matches!(
        SyncedIndex::assemble(source(), &bare, &store),
        Err(AssembleError::BadExport(_))
    ));
    assert!(SyncedIndex::assemble_with(source(), &bare, &store, FoldedNames::Skip).is_ok());
}

#[test]
fn a_folded_chunk_larger_than_its_listed_length_is_rejected_while_decompressing() {
    let r = rules(&["/"], &[]);
    let full = transformed(accented_tree(), ASCII);
    let (list, store) = chunked(&full, &r);
    let mut refs = list.folded().unwrap().to_vec();
    refs[0].len -= 1;
    let lying = ChunkList::new(list.header().clone(), list.main().to_vec()).with_folded(refs);
    assert!(matches!(
        SyncedIndex::assemble(source(), &lying, &store),
        Err(AssembleError::CorruptChunk(_))
    ));
}

#[test]
fn an_unsupported_format_version_is_refused_before_any_folded_chunk_is_read() {
    let r = rules(&["/"], &[]);
    let full = transformed(accented_tree(), ASCII);
    let (list, _) = chunked(&full, &r);
    let mut header = list.header().clone();
    header.format_version += 1;
    let future =
        ChunkList::new(header, list.main().to_vec()).with_folded(list.folded().unwrap().to_vec());
    assert!(matches!(
        SyncedIndex::assemble(source(), &future, &MemoryChunkStore::new()),
        Err(AssembleError::UnsupportedFormat { .. })
    ));
    assert!(future.check_supported().is_err());
}

#[test]
fn folded_chunks_of_a_small_change_are_mostly_reused() {
    let r = rules(&["/"], &[]);
    let cdc = ContentDefinedChunker::new(64, 256, 1024);
    let list_of = |entries: Vec<locate64_core::Entry>| {
        let mut store = MemoryChunkStore::new();
        transformed(entries, ASCII)
            .export(&r)
            .unwrap()
            .chunk_into(&cdc, &mut store)
            .unwrap()
    };
    let mut base = accented_tree();
    for i in 0..1500 {
        base.push(file(&format!("/r/\u{e9}t\u{e9}-x{i:05}.dat"), i, 1));
    }
    let before = list_of(base.clone());
    let mut more = base;
    more.push(file("/r/\u{e9}t\u{e9}-new.dat", 1, 1));
    let after = list_of(more);
    let old: Vec<_> = before.folded().unwrap().iter().map(|c| c.hash).collect();
    let fresh = after
        .folded()
        .unwrap()
        .iter()
        .filter(|c| !old.contains(&c.hash))
        .count();
    assert!(after.folded().unwrap().len() > 3);
    assert!((1..=3).contains(&fresh), "{fresh}");
}

// ---- the sync engine (`.scratch/export-sync/issues/04`) ----

/// A Server stand-in: serves one Chunk list and its Chunks, counts every
/// fetch and the requests live at once, and can corrupt a Chunk once (or
/// always) or fail after some fetches.
struct FakeServer {
    list: Mutex<ChunkList>,
    chunks: BTreeMap<ChunkHash, Vec<u8>>,
    fetches: Mutex<Vec<ChunkHash>>,
    corrupt_once: Mutex<BTreeSet<ChunkHash>>,
    corrupt_always: Mutex<BTreeSet<ChunkHash>>,
    fail_after: Mutex<Option<usize>>,
    /// Makes concurrent fetches overlap observably: `(bound, total)`; every
    /// fetch waits until `min(bound, fetches not yet done)` are live.
    overlap: Mutex<Option<(usize, usize)>>,
    done: AtomicUsize,
    /// A fetch of this Chunk panics.
    panic_on: Mutex<Option<ChunkHash>>,
    live: AtomicUsize,
    peak: AtomicUsize,
}

impl FakeServer {
    fn new(list: ChunkList, store: &MemoryChunkStore) -> FakeServer {
        let mut server = FakeServer {
            list: Mutex::new(list.clone()),
            chunks: BTreeMap::new(),
            fetches: Mutex::default(),
            corrupt_once: Mutex::default(),
            corrupt_always: Mutex::default(),
            fail_after: Mutex::new(None),
            overlap: Mutex::new(None),
            done: AtomicUsize::new(0),
            panic_on: Mutex::new(None),
            live: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
        };
        server.publish(list, store);
        server
    }

    /// Publishes a new Index version: its Chunks join the ones served.
    fn publish(&mut self, list: ChunkList, store: &MemoryChunkStore) {
        for h in store.list().unwrap() {
            self.chunks.insert(h, store.get(&h).unwrap().unwrap());
        }
        *self.list.lock().unwrap() = list;
    }

    fn fetch_count(&self) -> usize {
        self.fetches.lock().unwrap().len()
    }

    fn fetched(&self) -> Vec<ChunkHash> {
        self.fetches.lock().unwrap().clone()
    }

    fn reset(&self) {
        self.fetches.lock().unwrap().clear();
    }

    #[cfg(feature = "native")]
    fn peak(&self) -> usize {
        self.peak.load(Ordering::SeqCst)
    }
}

impl ChunkListSource for FakeServer {
    fn chunk_list(&self) -> Result<ChunkList, FetchError> {
        Ok(self.list.lock().unwrap().clone())
    }
}

impl ChunkFetcher for FakeServer {
    fn fetch(&self, h: &ChunkHash) -> Result<Vec<u8>, FetchError> {
        let now_live = self.live.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now_live, Ordering::SeqCst);
        if *self.panic_on.lock().unwrap() == Some(*h) {
            panic!("the fetcher panics on {h}");
        }
        let overlap = *self.overlap.lock().unwrap();
        if let Some((bound, total)) = overlap {
            common::until("requests overlap up to the bound", || {
                self.live.load(Ordering::SeqCst)
                    >= bound.min(total - self.done.load(Ordering::SeqCst))
            });
        }
        let result = {
            let mut log = self.fetches.lock().unwrap();
            if let Some(limit) = *self.fail_after.lock().unwrap()
                && log.len() >= limit
            {
                Err(FetchError::Network("connection lost".into()))
            } else {
                log.push(*h);
                let mut bytes = self.chunks[h].clone();
                if self.corrupt_once.lock().unwrap().remove(h)
                    || self.corrupt_always.lock().unwrap().contains(h)
                {
                    bytes = compressed(&bytes);
                }
                Ok(bytes)
            }
        };
        self.live.fetch_sub(1, Ordering::SeqCst);
        self.done.fetch_add(1, Ordering::SeqCst);
        result
    }
}

fn compressed(plain: &[u8]) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(plain, ruzstd::encoding::CompressionLevel::Fastest)
}

fn cdc() -> ContentDefinedChunker {
    ContentDefinedChunker::new(64, 256, 1024)
}

fn published(entries: Vec<locate64_core::Entry>) -> (ChunkList, MemoryChunkStore) {
    let mut store = MemoryChunkStore::new();
    let list = index_of(entries)
        .export(&rules(&["/"], &[]))
        .unwrap()
        .chunk_into(&cdc(), &mut store)
        .unwrap();
    (list, store)
}

fn unique(list: &ChunkList) -> BTreeSet<ChunkHash> {
    list.main().iter().map(|c| c.hash).collect()
}

/// A caller's sync loop, sequential: the engine does no I/O of its own, so a
/// driver is just this (it also runs under wasm).
fn run_with(
    state: &SyncState,
    server: &FakeServer,
    store: &mut dyn ChunkStore,
    folded: FoldedNames,
    now: u64,
    events: &mut Vec<SyncEvent>,
) -> Result<SyncReport, SyncError> {
    let list = server.chunk_list().map_err(SyncError::Source)?;
    let mut plan = SyncPlan::new(list, &*store, folded)?;
    events.push(plan.planned());
    loop {
        while !plan.missing().is_empty() {
            for h in plan.missing() {
                let bytes = server.fetch(&h).map_err(SyncError::Fetch)?;
                events.push(match plan.accept(&h, bytes, store)? {
                    Accepted::Stored { bytes } => SyncEvent::Fetched { bytes },
                    Accepted::Rejected => SyncEvent::Rejected { hash: h },
                    Accepted::AlreadyHad => unreachable!("only missing Chunks are fetched"),
                });
            }
        }
        match plan.finish(state, store, now)? {
            Finished::Swapped(report) => {
                events.push(SyncEvent::Swapped {
                    index_version: report.index_version,
                });
                return Ok(report);
            }
            Finished::Repair { hashes, bytes } => events.push(SyncEvent::Repairing {
                chunks: hashes.len(),
                bytes,
            }),
            Finished::Incomplete(_) => unreachable!("everything missing was fetched"),
        }
    }
}

fn run(
    state: &SyncState,
    server: &FakeServer,
    store: &mut dyn ChunkStore,
    now: u64,
) -> (Result<SyncReport, SyncError>, Vec<SyncEvent>) {
    let mut events = Vec::new();
    let result = run_with(state, server, store, FoldedNames::Include, now, &mut events);
    (result, events)
}

fn bigger_tree() -> Vec<locate64_core::Entry> {
    let mut t = tree();
    for i in 0..600 {
        t.push(file(&format!("/r/pub/more-{i:04}.dat"), i, 1));
    }
    t
}

#[test]
fn a_second_sync_with_an_unchanged_list_fetches_nothing() {
    let (list, served) = published(bigger_tree());
    let server = FakeServer::new(list.clone(), &served);
    let state = SyncState::new(source());
    let mut store = MemoryChunkStore::new();
    let (first, _) = run(&state, &server, &mut store, 100);
    assert_eq!(first.unwrap().fetched_chunks, unique(&list).len());
    server.reset();
    let (second, _) = run(&state, &server, &mut store, 200);
    let second = second.unwrap();
    assert_eq!(server.fetch_count(), 0);
    assert_eq!(second.fetched_chunks, 0);
    assert_eq!(second.reused_chunks, unique(&list).len());
    assert_eq!(state.last_synced(), Some(200));
    assert_eq!(state.index_version(), Some(list.header().index_version));
}

#[test]
fn after_a_small_change_only_the_new_chunks_are_fetched() {
    let (before, served) = published(bigger_tree());
    let mut server = FakeServer::new(before.clone(), &served);
    let state = SyncState::new(source());
    let mut store = MemoryChunkStore::new();
    run(&state, &server, &mut store, 1).0.unwrap();
    let mut changed = bigger_tree();
    changed.push(file("/r/pub/zzz-new.dat", 1, 1));
    let (after, served2) = published(changed);
    server.publish(after.clone(), &served2);
    server.reset();
    run(&state, &server, &mut store, 2).0.unwrap();
    let expected: BTreeSet<_> = unique(&after)
        .difference(&unique(&before))
        .copied()
        .collect();
    let got: BTreeSet<_> = server.fetched().into_iter().collect();
    assert!(!expected.is_empty() && expected.len() < unique(&after).len() / 2);
    assert_eq!(got, expected);
    assert_eq!(server.fetch_count(), expected.len());
}

#[test]
fn a_corrupted_chunk_is_rejected_and_fetched_again() {
    let (list, served) = published(bigger_tree());
    let server = FakeServer::new(list.clone(), &served);
    let bad = list.main()[1].hash;
    server.corrupt_once.lock().unwrap().insert(bad);
    let state = SyncState::new(source());
    let mut store = MemoryChunkStore::new();
    let (result, events) = run(&state, &server, &mut store, 1);
    result.unwrap();
    assert_eq!(server.fetched().iter().filter(|h| **h == bad).count(), 2);
    assert!(events.contains(&SyncEvent::Rejected { hash: bad }));
    assert!(SyncedIndex::assemble(source(), &list, &store).is_ok());
    assert!(state.current().is_some());
}

#[test]
fn a_chunk_that_stays_corrupt_fails_the_sync_and_is_never_stored() {
    let (list, served) = published(bigger_tree());
    let server = FakeServer::new(list.clone(), &served);
    let bad = list.main()[1].hash;
    server.corrupt_always.lock().unwrap().insert(bad);
    let state = SyncState::new(source());
    let mut store = MemoryChunkStore::new();
    let (result, _) = run(&state, &server, &mut store, 1);
    assert!(matches!(result, Err(SyncError::CorruptChunk(h)) if h == bad));
    assert!(!store.has(&bad).unwrap());
    assert!(state.current().is_none());
}

#[test]
fn an_interrupted_sync_resumes_without_fetching_stored_chunks_again() {
    let (list, served) = published(bigger_tree());
    let server = FakeServer::new(list.clone(), &served);
    let total = unique(&list).len();
    assert!(total > 6);
    *server.fail_after.lock().unwrap() = Some(total / 2);
    let state = SyncState::new(source());
    let mut store = MemoryChunkStore::new();
    let (first, _) = run(&state, &server, &mut store, 1);
    assert!(matches!(
        first,
        Err(SyncError::Fetch(FetchError::Network(_)))
    ));
    assert_eq!(store.list().unwrap().len(), total / 2);
    *server.fail_after.lock().unwrap() = None;
    let before = server.fetched();
    run(&state, &server, &mut store, 2).0.unwrap();
    let after = server.fetched();
    assert_eq!(after.len(), total);
    assert!(after[before.len()..].iter().all(|h| !before.contains(h)));
}

#[test]
fn a_failed_sync_keeps_the_previous_synced_index_and_readers_are_undisturbed_by_a_swap() {
    let (before, served) = published(bigger_tree());
    let mut server = FakeServer::new(before.clone(), &served);
    let state = SyncState::new(source());
    let mut store = MemoryChunkStore::new();
    run(&state, &server, &mut store, 1).0.unwrap();
    let held = state.current().unwrap();
    let count = |s: &SyncedIndex| search(s.index(), "zzz-new", &SearchOptions::default()).len();
    assert_eq!(count(&held), 0);

    let mut changed = bigger_tree();
    changed.push(file("/r/pub/zzz-new.dat", 1, 1));
    let (after, served2) = published(changed);
    server.publish(after, &served2);
    *server.fail_after.lock().unwrap() = Some(0);
    assert!(run(&state, &server, &mut store, 2).0.is_err());
    assert!(std::sync::Arc::ptr_eq(&held, &state.current().unwrap()));
    assert_eq!(state.last_synced(), Some(1));
    assert_eq!(count(&state.current().unwrap()), 0);

    *server.fail_after.lock().unwrap() = None;
    run(&state, &server, &mut store, 3).0.unwrap();
    assert_eq!(count(&held), 0);
    assert_eq!(count(&state.current().unwrap()), 1);
    assert_eq!(state.last_synced(), Some(3));
}

#[test]
fn an_export_that_cannot_be_assembled_keeps_the_previous_index() {
    let (before, served) = published(bigger_tree());
    let mut server = FakeServer::new(before, &served);
    let state = SyncState::new(source());
    let mut store = MemoryChunkStore::new();
    run(&state, &server, &mut store, 1).0.unwrap();
    let held = state.current().unwrap();
    // a list whose header claims more Entries than its Chunks hold
    let (good, served2) = published(vec![dir("/r", 1), file("/r/a", 1, 1)]);
    let mut header = good.header().clone();
    header.entry_count += 5;
    server.publish(ChunkList::new(header, good.main().to_vec()), &served2);
    let (result, _) = run(&state, &server, &mut store, 2);
    assert!(matches!(result, Err(SyncError::Assemble(_))));
    assert!(std::sync::Arc::ptr_eq(&held, &state.current().unwrap()));
}

#[test]
fn damaged_stored_chunks_are_all_found_at_once_and_progress_still_adds_up() {
    let (list, served) = published(bigger_tree());
    let server = FakeServer::new(list.clone(), &served);
    let total = unique(&list).len();
    let mut store = served.clone();
    let hashes: Vec<_> = unique(&list).into_iter().collect();
    // one missing (planned as needed), two damaged (found only at assembly)
    store.delete(&hashes[0]).unwrap();
    store.put(hashes[1], compressed(b"not it")).unwrap();
    store.put(hashes[2], compressed(b"nor this")).unwrap();
    let state = SyncState::new(source());
    let (result, events) = run(&state, &server, &mut store, 1);
    let report = result.unwrap();
    assert_eq!(server.fetch_count(), 3);
    let repairs: Vec<_> = events
        .iter()
        .filter(|e| matches!(e, SyncEvent::Repairing { .. }))
        .collect();
    assert_eq!(repairs.len(), 1, "one round, not one per Chunk");
    let by_hash: BTreeMap<_, _> = list
        .main()
        .iter()
        .map(|c| (c.hash, c.compressed_len))
        .collect();
    let SyncEvent::Planned {
        needed_chunks,
        reused_chunks,
        ..
    } = events[0]
    else {
        panic!("first event is Planned")
    };
    assert_eq!((needed_chunks, reused_chunks), (1, total - 1));
    assert_eq!(
        repairs[0],
        &SyncEvent::Repairing {
            chunks: 2,
            bytes: by_hash[&hashes[1]] + by_hash[&hashes[2]],
        }
    );
    let fetched = events
        .iter()
        .filter(|e| matches!(e, SyncEvent::Fetched { .. }))
        .count();
    assert_eq!(fetched, needed_chunks + 2);
    assert_eq!(report.fetched_chunks, 3);
    assert_eq!(report.reused_chunks, total - 3);
    assert_eq!(
        report.fetched_bytes + report.reused_bytes,
        by_hash.values().sum::<u64>()
    );
}

#[test]
fn garbage_collection_removes_what_no_live_list_names() {
    let (before, served) = published(bigger_tree());
    let mut server = FakeServer::new(before.clone(), &served);
    let state = SyncState::new(source());
    let mut store = MemoryChunkStore::new();
    run(&state, &server, &mut store, 1).0.unwrap();
    let (small, small_served) = published(vec![dir("/q", 1), file("/q/only-here.dat", 1, 1)]);
    let other = SyncState::new(SyncedSource::new(SERVER, "other"));
    run(
        &other,
        &FakeServer::new(small.clone(), &small_served),
        &mut store,
        1,
    )
    .0
    .unwrap();

    let (after, served2) = published(vec![dir("/r", 1), file("/r/a", 1, 1)]);
    server.publish(after.clone(), &served2);
    run(&state, &server, &mut store, 2).0.unwrap();
    // nothing is collected by a sync itself
    assert!(unique(&before).iter().all(|h| store.has(h).unwrap()));

    let live: BTreeSet<_> = state
        .live_hashes()
        .into_iter()
        .chain(other.live_hashes())
        .collect();
    let removed = collect_garbage(&mut store, live.iter().copied(), Duration::ZERO);
    let keep: BTreeSet<_> = unique(&after).union(&unique(&small)).copied().collect();
    let have: BTreeSet<_> = store.list().unwrap().into_iter().collect();
    assert_eq!(have, keep);
    assert_eq!(removed, unique(&before).difference(&keep).count());
    assert!(removed > 0);
    assert_eq!(collect_garbage(&mut store, live, Duration::ZERO), 0);
}

#[test]
fn an_unknown_export_format_fails_with_a_fluent_coded_error_before_any_fetch() {
    let (before, served) = published(bigger_tree());
    let mut server = FakeServer::new(before, &served);
    let state = SyncState::new(source());
    let mut store = MemoryChunkStore::new();
    run(&state, &server, &mut store, 1).0.unwrap();
    let held = state.current().unwrap();
    let (list, served2) = published(vec![dir("/r", 1)]);
    let mut header = list.header().clone();
    header.format_version = 2;
    server.publish(ChunkList::new(header, list.main().to_vec()), &served2);
    server.reset();
    let (result, _) = run(&state, &server, &mut store, 2);
    let err = result.unwrap_err();
    assert!(matches!(err, SyncError::UnsupportedFormat { version: 2 }));
    let message = err.message();
    assert_eq!(message.id, "sync-error-unsupported-format");
    assert_eq!(
        message.args,
        [("version", locate64_core::MessageArg::Number(2))]
    );
    assert_eq!(server.fetch_count(), 0);
    assert!(std::sync::Arc::ptr_eq(&held, &state.current().unwrap()));
}

#[test]
fn fetch_failures_are_told_apart_in_their_messages() {
    let id = |e: SyncError| e.message().id;
    assert_eq!(
        id(SyncError::Fetch(FetchError::Network("x".into()))),
        "sync-error-fetch"
    );
    assert_eq!(
        id(SyncError::Source(FetchError::Network("x".into()))),
        "sync-error-source"
    );
    assert_eq!(
        id(SyncError::Source(FetchError::AccessWithdrawn)),
        "sync-error-access-withdrawn"
    );
    assert_eq!(
        id(SyncError::Fetch(FetchError::VersionGone)),
        "sync-error-version-gone"
    );
}

#[test]
fn skipping_folded_names_fetches_only_the_main_stream() {
    let r = rules(&["/"], &[]);
    let mut store = MemoryChunkStore::new();
    let list = transformed(accented_tree(), ASCII)
        .export(&r)
        .unwrap()
        .chunk_into(&cdc(), &mut store)
        .unwrap();
    assert!(list.folded().is_some());
    let server = FakeServer::new(list.clone(), &store);
    let state = SyncState::new(source());
    let mut mine = MemoryChunkStore::new();
    run_with(
        &state,
        &server,
        &mut mine,
        FoldedNames::Skip,
        1,
        &mut Vec::new(),
    )
    .unwrap();
    let fetched: BTreeSet<_> = server.fetched().into_iter().collect();
    assert_eq!(fetched, unique(&list));
    assert!(state.current().unwrap().folded_names_not_synced());
}

#[test]
fn a_chunk_the_plan_no_longer_waits_for_is_not_taken_again_and_one_it_never_listed_is_refused() {
    let (list, served) = published(bigger_tree());
    let mut store = MemoryChunkStore::new();
    let mut plan = SyncPlan::new(list.clone(), &store, FoldedNames::Include).unwrap();
    let h = plan.missing()[0];
    let bytes = served.get(&h).unwrap().unwrap();
    assert!(matches!(
        plan.accept(&h, bytes.clone(), &mut store),
        Ok(Accepted::Stored { .. })
    ));
    let before = plan.report().clone();
    // a second answer for it (even a corrupt one) changes nothing
    assert_eq!(
        plan.accept(&h, vec![1, 2, 3], &mut store).unwrap(),
        Accepted::AlreadyHad
    );
    assert_eq!(
        plan.accept(&h, bytes, &mut store).unwrap(),
        Accepted::AlreadyHad
    );
    assert_eq!(plan.report(), &before);
    let stranger = ChunkHash::of(b"not in the list");
    assert!(matches!(
        plan.accept(&stranger, vec![], &mut store),
        Err(SyncError::NotInList(x)) if x == stranger
    ));
}

#[test]
fn a_finished_plan_refuses_further_use() {
    let (list, served) = published(bigger_tree());
    let server = FakeServer::new(list.clone(), &served);
    let state = SyncState::new(source());
    let mut store = MemoryChunkStore::new();
    let mut plan = SyncPlan::new(list, &store, FoldedNames::Include).unwrap();
    for h in plan.missing() {
        plan.accept(&h, server.fetch(&h).unwrap(), &mut store)
            .unwrap();
    }
    assert!(matches!(
        plan.finish(&state, &mut store, 1),
        Ok(Finished::Swapped(_))
    ));
    let h = *served.list().unwrap().first().unwrap();
    let bytes = served.get(&h).unwrap().unwrap();
    assert!(matches!(
        plan.accept(&h, bytes, &mut store),
        Err(SyncError::Finished)
    ));
    assert!(matches!(
        plan.finish(&state, &mut store, 2),
        Err(SyncError::Finished)
    ));
    assert_eq!(state.last_synced(), Some(1));
}

#[test]
fn a_chunk_in_both_streams_is_planned_fetched_and_counted_once() {
    let (list, served) = published(bigger_tree());
    let mut header = list.header().clone();
    header.transform_id = Some("t".into());
    let twice = ChunkList::new(header, list.main().to_vec()).with_folded(list.main().to_vec());
    let mut store = MemoryChunkStore::new();
    let mut plan = SyncPlan::new(twice, &store, FoldedNames::Include).unwrap();
    let SyncEvent::Planned {
        needed_chunks,
        needed_bytes,
        ..
    } = plan.planned()
    else {
        panic!()
    };
    assert_eq!(needed_chunks, unique(&list).len());
    assert_eq!(needed_bytes, list.main_size() - duplicates_size(&list));
    for h in plan.missing() {
        plan.accept(&h, served.get(&h).unwrap().unwrap(), &mut store)
            .unwrap();
    }
    assert_eq!(plan.report().fetched_chunks, unique(&list).len());
    assert!(plan.missing().is_empty());
}

/// Bytes the list counts for Chunks it repeats.
fn duplicates_size(list: &ChunkList) -> u64 {
    let mut seen = BTreeSet::new();
    list.main()
        .iter()
        .filter(|c| !seen.insert(c.hash))
        .map(|c| c.compressed_len)
        .sum()
}

/// A store whose reads of one Chunk always come back damaged.
struct LyingStore(MemoryChunkStore, ChunkHash);

impl ChunkStore for LyingStore {
    fn has(&self, h: &ChunkHash) -> Result<bool, locate64_core::ChunkStoreError> {
        self.0.has(h)
    }
    fn get(&self, h: &ChunkHash) -> Result<Option<Vec<u8>>, locate64_core::ChunkStoreError> {
        if *h == self.1 {
            return Ok(Some(compressed(b"damaged")));
        }
        self.0.get(h)
    }
    fn put(&mut self, h: ChunkHash, b: Vec<u8>) -> Result<(), locate64_core::ChunkStoreError> {
        self.0.put(h, b)
    }
    fn delete(&mut self, h: &ChunkHash) -> Result<(), locate64_core::ChunkStoreError> {
        self.0.delete(h)
    }
    fn list(&self) -> Result<Vec<ChunkHash>, locate64_core::ChunkStoreError> {
        self.0.list()
    }
    fn list_idle(&self, i: Duration) -> Result<Vec<ChunkHash>, locate64_core::ChunkStoreError> {
        self.0.list_idle(i)
    }
}

#[test]
fn a_store_that_keeps_returning_damaged_bytes_runs_out_of_repair_rounds() {
    let (list, served) = published(bigger_tree());
    let server = FakeServer::new(list.clone(), &served);
    let mut store = LyingStore(MemoryChunkStore::new(), list.main()[0].hash);
    let state = SyncState::new(source());
    let mut plan = SyncPlan::new(list, &store, FoldedNames::Include).unwrap();
    let mut repairs = 0;
    let result = loop {
        for h in plan.missing() {
            plan.accept(&h, server.fetch(&h).unwrap(), &mut store)
                .unwrap();
        }
        match plan.finish(&state, &mut store, 1) {
            Ok(Finished::Repair { .. }) => repairs += 1,
            other => break other,
        }
    };
    assert_eq!(repairs, 2);
    assert!(matches!(
        result,
        Err(SyncError::Assemble(AssembleError::CorruptChunk(_)))
    ));
    assert!(state.current().is_none());
}

#[test]
fn chunks_of_the_folded_stream_are_collected_once_the_database_syncs_without_it() {
    let r = rules(&["/"], &[]);
    let mut served = MemoryChunkStore::new();
    let list = transformed(accented_tree(), ASCII)
        .export(&r)
        .unwrap()
        .chunk_into(&cdc(), &mut served)
        .unwrap();
    let folded: BTreeSet<_> = list.folded().unwrap().iter().map(|c| c.hash).collect();
    let main = unique(&list);
    let only_folded: BTreeSet<_> = folded.difference(&main).copied().collect();
    assert!(!only_folded.is_empty());
    let server = FakeServer::new(list, &served);
    let state = SyncState::new(source());
    let mut store = MemoryChunkStore::new();
    run_with(
        &state,
        &server,
        &mut store,
        FoldedNames::Include,
        1,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(
        collect_garbage(&mut store, state.live_hashes(), Duration::ZERO),
        0
    );
    run_with(
        &state,
        &server,
        &mut store,
        FoldedNames::Skip,
        2,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(
        collect_garbage(&mut store, state.live_hashes(), Duration::ZERO),
        only_folded.len()
    );
    let have: BTreeSet<_> = store.list().unwrap().into_iter().collect();
    assert_eq!(have, main);
}

#[cfg(feature = "native")]
mod native {
    use super::*;
    use locate64_core::DEFAULT_GC_GRACE;
    use locate64_core::{DirChunkStore, SyncOptions, sync};

    fn drive(
        state: &SyncState,
        server: &FakeServer,
        store: &mut dyn ChunkStore,
        bound: usize,
        now: u64,
    ) -> (Result<SyncReport, SyncError>, Vec<SyncEvent>) {
        let mut events = Vec::new();
        let result = sync(
            state,
            server,
            server,
            store,
            SyncOptions::new().max_in_flight(bound),
            now,
            &mut |e| events.push(e),
        );
        (result, events)
    }

    #[test]
    fn the_driver_runs_requests_concurrently_but_never_beyond_the_bound() {
        let (list, served) = published(bigger_tree());
        let total = unique(&list).len();
        assert!(total > 8);
        let server = FakeServer::new(list.clone(), &served);
        *server.overlap.lock().unwrap() = Some((3, total));
        let state = SyncState::new(source());
        let mut store = MemoryChunkStore::new();
        let (result, events) = drive(&state, &server, &mut store, 3, 1);
        let report = result.unwrap();
        assert_eq!(server.peak(), 3);
        assert_eq!(report.fetched_chunks, total);
        let bytes: u64 = events
            .iter()
            .filter_map(|e| match e {
                SyncEvent::Fetched { bytes } => Some(*bytes),
                _ => None,
            })
            .sum();
        let SyncEvent::Planned {
            needed_bytes,
            needed_chunks,
            ..
        } = events[0]
        else {
            panic!()
        };
        assert_eq!((needed_chunks, needed_bytes), (total, bytes));
        assert!(matches!(events.last(), Some(SyncEvent::Swapped { .. })));
        assert!(state.current().is_some());
    }

    #[test]
    fn a_bound_of_one_fetches_one_chunk_at_a_time() {
        let (list, served) = published(bigger_tree());
        let total = unique(&list).len();
        let server = FakeServer::new(list, &served);
        *server.overlap.lock().unwrap() = Some((1, total));
        let state = SyncState::new(source());
        drive(&state, &server, &mut MemoryChunkStore::new(), 1, 1)
            .0
            .unwrap();
        assert_eq!(server.peak(), 1);
    }

    #[test]
    fn a_failure_in_the_driver_keeps_what_arrived_and_the_previous_state() {
        let (list, served) = published(bigger_tree());
        let server = FakeServer::new(list.clone(), &served);
        let total = unique(&list).len();
        *server.fail_after.lock().unwrap() = Some(total / 2);
        let state = SyncState::new(source());
        let mut store = MemoryChunkStore::new();
        let (first, _) = drive(&state, &server, &mut store, 4, 1);
        assert!(matches!(first, Err(SyncError::Fetch(_))));
        assert_eq!(store.list().unwrap().len(), total / 2);
        assert!(state.current().is_none());
        *server.fail_after.lock().unwrap() = None;
        drive(&state, &server, &mut store, 4, 2).0.unwrap();
        assert_eq!(server.fetch_count(), total);
    }

    #[test]
    fn the_driver_refetches_a_corrupted_chunk() {
        let (list, served) = published(bigger_tree());
        let server = FakeServer::new(list.clone(), &served);
        let bad = list.main()[1].hash;
        server.corrupt_once.lock().unwrap().insert(bad);
        let state = SyncState::new(source());
        let (result, events) = drive(&state, &server, &mut MemoryChunkStore::new(), 4, 1);
        result.unwrap();
        assert!(events.contains(&SyncEvent::Rejected { hash: bad }));
    }

    #[test]
    fn a_panicking_fetcher_fails_the_sync_instead_of_hanging_it() {
        let (list, served) = published(bigger_tree());
        let bad = list.main()[3].hash;
        let server = std::sync::Arc::new(FakeServer::new(list, &served));
        *server.panic_on.lock().unwrap() = Some(bad);
        let state = std::sync::Arc::new(SyncState::new(source()));
        let outcome = std::sync::Arc::new(Mutex::new(None));
        let (s2, st2, o2) = (server.clone(), state.clone(), outcome.clone());
        std::thread::spawn(move || {
            let result = drive(&st2, &s2, &mut MemoryChunkStore::new(), 3, 1).0;
            *o2.lock().unwrap() = Some(result);
        });
        common::until("the sync returns", || outcome.lock().unwrap().is_some());
        let result = outcome.lock().unwrap().take().unwrap();
        assert!(matches!(
            result,
            Err(SyncError::Fetch(FetchError::Network(why))) if why == "fetcher panicked"
        ));
        assert!(state.current().is_none());
    }

    fn bytes_for(plain: &[u8]) -> (ChunkHash, Vec<u8>) {
        (ChunkHash::of(plain), compressed(plain))
    }

    #[test]
    fn chunks_persist_across_opens_and_are_listed_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let (h, stored) = bytes_for(b"hello chunk");
        {
            let mut s = DirChunkStore::open(dir.path()).unwrap();
            assert!(!s.has(&h).unwrap());
            s.put(h, stored.clone()).unwrap();
        }
        let mut s = DirChunkStore::open(dir.path()).unwrap();
        assert!(s.has(&h).unwrap());
        assert_eq!(s.get(&h).unwrap(), Some(stored));
        assert_eq!(s.list().unwrap(), vec![h]);
        s.delete(&h).unwrap();
        assert!(!s.has(&h).unwrap());
        assert_eq!(s.get(&h).unwrap(), None);
        s.delete(&h).unwrap();
    }

    #[test]
    fn a_put_leaves_no_partial_file_and_no_leftover_temporary() {
        let dir = tempfile::tempdir().unwrap();
        let (h, stored) = bytes_for(b"x");
        let mut s = DirChunkStore::open(dir.path()).unwrap();
        s.put(h, stored).unwrap();
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, vec![h.to_hex()]);
    }

    #[test]
    fn open_removes_only_temporaries_idle_past_the_grace_and_list_keeps_canonical_names() {
        let dir = tempfile::tempdir().unwrap();
        let tmp = dir.path().join(".abc.tmp.1.2");
        std::fs::write(&tmp, b"partial").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"mine").unwrap();
        let (h, stored) = bytes_for(b"canonical");
        // an uppercase spelling of a hash is not the store's file
        std::fs::write(dir.path().join(h.to_hex().to_uppercase()), &stored).unwrap();
        let s = DirChunkStore::open(dir.path()).unwrap();
        assert!(
            tmp.exists(),
            "a fresh temporary may be another process's write"
        );
        assert!(dir.path().join("notes.txt").exists());
        assert!(s.list().unwrap().is_empty());
        DirChunkStore::open_with_grace(dir.path(), Duration::ZERO).unwrap();
        assert!(!tmp.exists());
        assert!(dir.path().join("notes.txt").exists());
    }

    #[test]
    fn a_damaged_file_is_found_at_assembly_and_refetched() {
        let dir = tempfile::tempdir().unwrap();
        let (list, served) = published(bigger_tree());
        let server = FakeServer::new(list.clone(), &served);
        let state = SyncState::new(source());
        let mut store = DirChunkStore::open(dir.path()).unwrap();
        drive(&state, &server, &mut store, 4, 1).0.unwrap();
        let victim = list.main()[2].hash;
        std::fs::write(dir.path().join(victim.to_hex()), b"damaged").unwrap();
        server.reset();
        let mut store = DirChunkStore::open(dir.path()).unwrap();
        let fresh = SyncState::new(source());
        drive(&fresh, &server, &mut store, 4, 2).0.unwrap();
        assert_eq!(server.fetched(), vec![victim]);
        assert!(fresh.current().is_some());
    }

    #[test]
    fn two_states_alternately_syncing_into_one_directory_survive_the_owners_collection() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = DirChunkStore::open(dir.path()).unwrap();
        let (a1, a1s) = published(bigger_tree());
        let mut a_server = FakeServer::new(a1.clone(), &a1s);
        let (b1, b1s) = published(vec![common::dir("/q", 1), file("/q/b.dat", 1, 1)]);
        let b_server = FakeServer::new(b1.clone(), &b1s);
        let a = SyncState::new(source());
        let b = SyncState::new(SyncedSource::new(SERVER, "b"));
        drive(&a, &a_server, &mut store, 4, 1).0.unwrap();
        drive(&b, &b_server, &mut store, 4, 1).0.unwrap();
        let mut changed = bigger_tree();
        changed.push(file("/r/pub/zzz-new.dat", 1, 1));
        let (a2, a2s) = published(changed);
        a_server.publish(a2.clone(), &a2s);
        drive(&a, &a_server, &mut store, 4, 2).0.unwrap();
        let live: Vec<_> = a.live_hashes().into_iter().chain(b.live_hashes()).collect();
        let removed = collect_garbage(&mut store, live, Duration::ZERO);
        assert!(removed > 0);
        let keep: BTreeSet<_> = unique(&a2).union(&unique(&b1)).copied().collect();
        let have: BTreeSet<_> = store.list().unwrap().into_iter().collect();
        assert_eq!(have, keep);
        // both still assemble from what is left
        for (state, list) in [(&a, &a2), (&b, &b1)] {
            assert!(SyncedIndex::assemble(state.source().clone(), list, &store).is_ok());
        }
    }

    #[test]
    fn collection_spares_chunks_younger_than_the_grace_period() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = DirChunkStore::open(dir.path()).unwrap();
        let (h, stored) = bytes_for(b"just written by another sync");
        store.put(h, stored).unwrap();
        assert_eq!(collect_garbage(&mut store, [], DEFAULT_GC_GRACE), 0);
        assert!(store.has(&h).unwrap());
        assert_eq!(collect_garbage(&mut store, [], Duration::ZERO), 1);
        assert!(!store.has(&h).unwrap());
    }
}

#[test]
fn a_rule_sets_identity_ignores_rule_order_and_differs_when_the_rules_differ() {
    let a = rules(&["/r/pub", "/r/x"], &["/r/pub/secret"]);
    let b = rules(&["/r/x", "/r/pub", "/r/pub"], &["/r/pub/secret"]);
    assert_eq!(a.identity(), b.identity());
    assert_ne!(a.identity(), rules(&["/r/pub", "/r/x"], &[]).identity());
    // an allow and a deny of one path are not the same rule set
    assert_ne!(
        rules(&["/r"], &[]).identity(),
        rules(&[], &["/r"]).identity()
    );
    assert_eq!(a.identity().len(), 64);
    assert!(
        a.identity()
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
}

#[test]
fn a_chunk_list_survives_its_json_form_with_and_without_folded_names() {
    let transform = Some("und-t-und-latn-d0-ascii");
    for with_transform in [false, true] {
        let index = Index::load(bytes_of(
            tree(),
            with_transform.then_some(transform).flatten(),
        ))
        .unwrap();
        let (list, _) = chunked(&index, &rules(&["/r"], &[]));
        assert_eq!(list.folded().is_some(), with_transform);
        let json = list.to_json();
        assert_eq!(json["export_size"], list.export_size());
        assert_eq!(json["main_size"], list.main_size());
        assert_eq!(json["folded_size"], list.folded_size());
        assert_eq!(json["format_version"], list.header().format_version);
        assert_eq!(ChunkList::from_json(&json), Some(list));
    }
}

#[test]
fn a_malformed_chunk_list_json_is_refused() {
    let index = Index::load(bytes_of(tree(), None)).unwrap();
    let (list, _) = chunked(&index, &rules(&["/r"], &[]));
    let good = list.to_json();
    for field in ["format_version", "index_version", "entry_count", "main"] {
        let mut v = good.clone();
        v.as_object_mut().unwrap().remove(field);
        assert_eq!(ChunkList::from_json(&v), None, "{field}");
    }
    let mut v = good.clone();
    v["main"][0]["hash"] = "XYZ".into();
    assert_eq!(ChunkList::from_json(&v), None);
}

/// The HTTP mapping of a Chunk-list source and Chunk fetcher
/// (`.scratch/export-sync/issues/06`), against a scripted transport.
mod http {
    use super::*;
    use locate64_core::{Conditions, HttpExport, HttpGet, HttpReply, chunk_path, export_path};

    /// Answers by path from a script and records every request.
    struct Script {
        replies: Mutex<BTreeMap<String, Vec<HttpReply>>>,
        seen: Mutex<Vec<Seen>>,
    }

    /// A request: its path, `If-None-Match` and `Locate64-Chunk-List`.
    type Seen = (String, Option<String>, Option<String>);

    impl Script {
        fn new() -> Script {
            Script {
                replies: Mutex::default(),
                seen: Mutex::default(),
            }
        }
        /// The next answer for `path` (the last one repeats).
        fn then(&self, path: &str, status: u16, etag: Option<&str>, body: &[u8]) -> &Script {
            self.replies
                .lock()
                .unwrap()
                .entry(path.to_string())
                .or_default()
                .push(HttpReply {
                    status,
                    etag: etag.map(str::to_string),
                    body: body.to_vec(),
                });
            self
        }
        fn seen(&self) -> Vec<Seen> {
            self.seen.lock().unwrap().clone()
        }
    }

    impl HttpGet for Script {
        fn get(&self, path: &str, c: Conditions<'_>) -> Result<HttpReply, String> {
            self.seen.lock().unwrap().push((
                path.to_string(),
                c.if_none_match.map(str::to_string),
                c.chunk_list.map(str::to_string),
            ));
            let mut replies = self.replies.lock().unwrap();
            let queue = replies.get_mut(path).ok_or("connection refused")?;
            Ok(if queue.len() > 1 {
                queue.remove(0)
            } else {
                queue[0].clone()
            })
        }
    }

    fn list_json() -> (ChunkList, Vec<u8>) {
        let (list, _) = published(tree());
        let body = serde_json::to_vec(&list.to_json()).unwrap();
        (list, body)
    }

    #[test]
    fn paths_name_the_database_and_the_chunk() {
        assert_eq!(export_path("main"), "/api/v1/databases/main/export");
        let h = ChunkHash::of(b"x");
        assert_eq!(chunk_path(&h), format!("/api/v1/chunks/{h}"));
    }

    #[test]
    fn a_200_is_the_list_and_the_next_request_revalidates_with_its_etag() {
        let (list, body) = list_json();
        let script = Script::new();
        script
            .then(&export_path("main"), 200, Some("\"7-a\""), &body)
            .then(&export_path("main"), 304, Some("\"7-a\""), b"");
        let http = HttpExport::new(script, "main");
        assert_eq!(http.chunk_list().unwrap(), list);
        // the 304 answers with the list the client already holds
        assert_eq!(http.chunk_list().unwrap(), list);
        let seen = http.transport().seen();
        assert_eq!(seen[0].1, None);
        assert_eq!(seen[1].1.as_deref(), Some("\"7-a\""));
    }

    #[test]
    fn a_list_held_from_an_earlier_run_is_revalidated_by_the_first_request() {
        let (list, _) = list_json();
        let script = Script::new();
        script.then(&export_path("main"), 304, Some("\"7-a\""), b"");
        let http = HttpExport::with_held(script, "main", Some("\"7-a\"".into()), list.clone());
        assert_eq!(
            http.held(),
            Some((Some("\"7-a\"".to_string()), list.clone()))
        );
        assert_eq!(http.chunk_list().unwrap(), list);
        assert_eq!(http.transport().seen()[0].1.as_deref(), Some("\"7-a\""));
        // nothing is held before the first answer
        assert_eq!(HttpExport::new(Script::new(), "main").held(), None);
    }

    #[test]
    fn a_list_the_server_sent_without_an_etag_is_held_without_one_and_never_revalidated() {
        let (list, body) = list_json();
        let script = Script::new();
        script.then(&export_path("main"), 200, None, &body).then(
            &export_path("main"),
            200,
            None,
            &body,
        );
        let http = HttpExport::new(script, "main");
        assert_eq!(http.chunk_list().unwrap(), list);
        assert_eq!(http.held(), Some((None, list.clone())));
        assert_eq!(http.chunk_list().unwrap(), list);
        assert!(http.transport().seen().iter().all(|s| s.1.is_none()));
    }

    #[test]
    fn refusals_failures_and_nonsense_on_the_list_are_told_apart() {
        for (status, body, expected) in [
            (403, &b""[..], FetchError::AccessWithdrawn),
            (404, b"", FetchError::AccessWithdrawn),
            (500, b"", FetchError::Network("HTTP 500".into())),
            (401, b"", FetchError::Network("HTTP 401".into())),
            (
                200,
                b"not json",
                FetchError::Network("the Chunk list is malformed".into()),
            ),
            (
                304,
                b"",
                FetchError::Network("304 without a Chunk list to revalidate".into()),
            ),
        ] {
            let script = Script::new();
            script.then(&export_path("main"), status, None, body);
            let http = HttpExport::new(script, "main");
            assert_eq!(http.chunk_list().unwrap_err(), expected, "{status}");
        }
        // a transport failure is a network failure
        let http = HttpExport::new(Script::new(), "main");
        assert_eq!(
            http.chunk_list().unwrap_err(),
            FetchError::Network("connection refused".into())
        );
    }

    #[test]
    fn a_chunk_is_its_bytes_and_a_404_403_or_410_is_the_version_gone() {
        let h = ChunkHash::of(b"c");
        let script = Script::new();
        script
            .then(&chunk_path(&h), 200, None, b"stored")
            .then(&chunk_path(&ChunkHash::of(b"d")), 404, None, b"")
            .then(&chunk_path(&ChunkHash::of(b"e")), 403, None, b"")
            .then(&chunk_path(&ChunkHash::of(b"f")), 503, None, b"")
            .then(&chunk_path(&ChunkHash::of(b"g")), 410, None, b"");
        let http = HttpExport::new(script, "main");
        assert_eq!(http.fetch(&h).unwrap(), b"stored");
        assert_eq!(
            http.fetch(&ChunkHash::of(b"d")),
            Err(FetchError::VersionGone)
        );
        assert_eq!(
            http.fetch(&ChunkHash::of(b"e")),
            Err(FetchError::VersionGone)
        );
        assert_eq!(
            http.fetch(&ChunkHash::of(b"f")),
            Err(FetchError::Network("HTTP 503".into()))
        );
        assert_eq!(
            http.fetch(&ChunkHash::of(b"g")),
            Err(FetchError::VersionGone)
        );
    }

    #[test]
    fn a_chunk_request_names_the_held_list_by_the_chunk_list_header() {
        let (_, body) = list_json();
        let h = ChunkHash::of(b"c");
        let script = Script::new();
        script
            .then(&export_path("main"), 200, Some("\"7-a\""), &body)
            .then(&chunk_path(&h), 200, None, b"stored");
        let http = HttpExport::new(script, "main");
        http.fetch(&h).unwrap();
        http.chunk_list().unwrap();
        http.fetch(&h).unwrap();
        let seen = http.transport().seen();
        // no list held yet: no condition; then the held list's ETag
        assert_eq!(seen[0].2, None);
        assert_eq!(seen[2].2.as_deref(), Some("\"7-a\""));
        assert_eq!(seen[2].1, None);
    }

    #[test]
    fn after_a_chunk_404_the_next_list_request_is_unconditional() {
        let (_, body) = list_json();
        let h = ChunkHash::of(b"gone");
        let script = Script::new();
        script
            .then(&export_path("main"), 200, Some("\"7-a\""), &body)
            .then(&chunk_path(&h), 404, None, b"");
        let http = HttpExport::new(script, "main");
        http.chunk_list().unwrap();
        assert_eq!(http.fetch(&h), Err(FetchError::VersionGone));
        http.chunk_list().unwrap();
        let seen = http.transport().seen();
        assert_eq!(seen.last().unwrap().1, None);
    }
}

#[cfg(feature = "native")]
mod native_http {
    use super::*;
    use locate64_core::{SyncOptions, sync};

    /// A Server whose list moves on (or whose access ends) at a chosen fetch.
    struct Moving {
        old: FakeServer,
        new: FakeServer,
        /// Fetches of the old list answered `VersionGone`.
        moved: AtomicUsize,
        withdrawn: Mutex<bool>,
        list_requests: AtomicUsize,
    }

    impl ChunkListSource for Moving {
        fn chunk_list(&self) -> Result<ChunkList, FetchError> {
            self.list_requests.fetch_add(1, Ordering::SeqCst);
            if *self.withdrawn.lock().unwrap() {
                return Err(FetchError::AccessWithdrawn);
            }
            if self.moved.load(Ordering::SeqCst) > 0 {
                self.new.chunk_list()
            } else {
                self.old.chunk_list()
            }
        }
    }

    impl ChunkFetcher for Moving {
        fn fetch(&self, h: &ChunkHash) -> Result<Vec<u8>, FetchError> {
            if self.moved.load(Ordering::SeqCst) > 0 {
                return self.new.fetch(h);
            }
            self.moved.fetch_add(1, Ordering::SeqCst);
            Err(FetchError::VersionGone)
        }
    }

    fn moving() -> (Moving, ChunkList) {
        let (old, served_old) = published(tree());
        let (new, served_new) = published(bigger_tree());
        (
            Moving {
                old: FakeServer::new(old, &served_old),
                new: FakeServer::new(new.clone(), &served_new),
                moved: AtomicUsize::new(0),
                withdrawn: Mutex::new(false),
                list_requests: AtomicUsize::new(0),
            },
            new,
        )
    }

    #[test]
    fn a_chunk_that_is_gone_makes_the_sync_ask_for_the_list_again_and_continue() {
        let (server, new) = moving();
        let state = SyncState::new(source());
        let mut store = MemoryChunkStore::new();
        let report = sync(
            &state,
            &server,
            &server,
            &mut store,
            SyncOptions::new(),
            5,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(server.list_requests.load(Ordering::SeqCst), 2);
        assert_eq!(report.index_version, new.header().index_version);
        assert!(state.current().is_some());
    }

    #[test]
    fn a_list_that_keeps_moving_ends_the_sync_instead_of_looping() {
        struct Never(ChunkList);
        impl ChunkListSource for Never {
            fn chunk_list(&self) -> Result<ChunkList, FetchError> {
                Ok(self.0.clone())
            }
        }
        impl ChunkFetcher for Never {
            fn fetch(&self, _: &ChunkHash) -> Result<Vec<u8>, FetchError> {
                Err(FetchError::VersionGone)
            }
        }
        let (list, _) = published(tree());
        let server = Never(list);
        let state = SyncState::new(source());
        let result = sync(
            &state,
            &server,
            &server,
            &mut MemoryChunkStore::new(),
            SyncOptions::new(),
            5,
            &mut |_| {},
        );
        assert!(matches!(
            result,
            Err(SyncError::Fetch(FetchError::VersionGone))
        ));
    }

    #[test]
    fn withdrawn_access_deletes_the_synced_index_but_a_network_failure_keeps_it() {
        let (server, _) = moving();
        server.moved.store(1, Ordering::SeqCst);
        let state = SyncState::new(source());
        let mut store = MemoryChunkStore::new();
        let opts = SyncOptions::new();
        sync(&state, &server, &server, &mut store, opts, 5, &mut |_| {}).unwrap();
        assert!(state.current().is_some());
        let unreachable = Down::Network;
        let result = sync(
            &state,
            &unreachable,
            &unreachable,
            &mut store,
            opts,
            6,
            &mut |_| {},
        );
        assert!(matches!(
            result,
            Err(SyncError::Source(FetchError::Network(_)))
        ));
        assert!(state.current().is_some());
        assert_eq!(state.last_synced(), Some(5));
        *server.withdrawn.lock().unwrap() = true;
        let result = sync(&state, &server, &server, &mut store, opts, 7, &mut |_| {});
        assert!(matches!(
            result,
            Err(SyncError::Source(FetchError::AccessWithdrawn))
        ));
        assert!(state.current().is_none());
        assert_eq!(state.last_synced(), None);
        assert!(state.live_hashes().is_empty());
        // and the Chunks nothing needs any more can be collected
        assert!(collect_garbage(&mut store, state.live_hashes(), Duration::ZERO) > 0);
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn a_refused_chunk_does_not_delete_the_synced_index() {
        struct Refuses(ChunkList);
        impl ChunkListSource for Refuses {
            fn chunk_list(&self) -> Result<ChunkList, FetchError> {
                Ok(self.0.clone())
            }
        }
        impl ChunkFetcher for Refuses {
            fn fetch(&self, _: &ChunkHash) -> Result<Vec<u8>, FetchError> {
                Err(FetchError::AccessWithdrawn)
            }
        }
        let (server, _) = moving();
        server.moved.store(1, Ordering::SeqCst);
        let state = SyncState::new(source());
        let mut store = MemoryChunkStore::new();
        let opts = SyncOptions::new();
        sync(&state, &server, &server, &mut store, opts, 5, &mut |_| {}).unwrap();
        let (list, _) = published(tree());
        let refuses = Refuses(list);
        let result = sync(&state, &refuses, &refuses, &mut store, opts, 6, &mut |_| {});
        assert!(matches!(
            result,
            Err(SyncError::Fetch(FetchError::AccessWithdrawn))
        ));
        assert!(state.current().is_some());
        assert_eq!(state.last_synced(), Some(5));
    }

    enum Down {
        Network,
    }
    impl ChunkListSource for Down {
        fn chunk_list(&self) -> Result<ChunkList, FetchError> {
            match self {
                Down::Network => Err(FetchError::Network("down".into())),
            }
        }
    }
    impl ChunkFetcher for Down {
        fn fetch(&self, _: &ChunkHash) -> Result<Vec<u8>, FetchError> {
            unreachable!()
        }
    }
}

// ---- native storage (`.scratch/export-sync/issues/08`) ----

#[cfg(feature = "native")]
mod storage {
    use super::*;
    use locate64_core::{DirChunkStore, SavedState, SyncedStorage};

    /// Chunks `index` for everyone into `store`; the state a sync would save.
    fn saved(index: &Index, store: &mut DirChunkStore, etag: &str) -> SavedState {
        let export = index.export(&rules(&["/"], &[])).expect("export builds");
        let list = export
            .chunk_into(&FixedChunker::new(512), store)
            .expect("chunks");
        SavedState {
            list,
            etag: Some(etag.into()),
            last_synced: 42,
            folded_names: FoldedNames::Include,
        }
    }

    fn bytes_for(plain: &[u8]) -> (ChunkHash, Vec<u8>) {
        (ChunkHash::of(plain), compressed(plain))
    }

    #[test]
    fn a_saved_state_loads_again_and_assembles_the_same_hits_from_the_chunk_store() {
        let dir = tempfile::tempdir().unwrap();
        let server = SyncedStorage::new(dir.path()).server(SERVER, None);
        let mut store = server.chunks().unwrap();
        let index = index_of(tree());
        let state = saved(&index, &mut store, "\"v1\"");
        let file = server.state("alice", "main");
        assert_eq!(file.load().unwrap(), None);
        assert!(server.databases("alice").is_empty());
        file.save(&state).unwrap();
        server.state("alice", "media").save(&state).unwrap();
        assert_eq!(server.databases("alice"), ["main", "media"]);
        assert!(server.databases("bob").is_empty());
        let loaded = file.load().unwrap().unwrap();
        assert_eq!(loaded, state);
        assert_eq!(loaded.index_version(), state.list.header().index_version);
        let synced = loaded.assemble(source(), &store).unwrap();
        let opts = SearchOptions::new();
        assert_eq!(
            rows(&search(synced.index(), "", &opts)),
            rows(&search(&index, "", &opts))
        );
        file.delete().unwrap();
        file.delete().unwrap();
        assert_eq!(file.load().unwrap(), None);
    }

    #[test]
    fn a_state_without_an_etag_saves_and_loads_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let server = SyncedStorage::new(dir.path()).server(SERVER, None);
        let mut store = server.chunks().unwrap();
        let mut state = saved(&index_of(tree()), &mut store, "unused");
        state.etag = None;
        let file = server.state("alice", "main");
        file.save(&state).unwrap();
        assert_eq!(file.load().unwrap().unwrap().etag, None);
    }

    #[test]
    fn a_synced_index_opens_from_its_assembled_file_without_the_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let server = SyncedStorage::new(dir.path()).server(SERVER, None);
        let mut store = server.chunks().unwrap();
        let index = index_of(tree());
        let state = saved(&index, &mut store, "\"e\"");
        let file = server.state("alice", "main");
        file.store_index(&state, &store).unwrap();
        assert!(file.index_path().is_file());
        // the Chunks are not needed once the file is there
        for hash in store.list().unwrap() {
            store.delete(&hash).unwrap();
        }
        let opened = file.open_index(&server, &state, source()).unwrap();
        assert!(!opened.reassembled);
        let opts = SearchOptions::new();
        assert_eq!(
            rows(&search(opened.index.index(), "", &opts)),
            rows(&search(&index, "", &opts))
        );
        assert_eq!(opened.index.source(), &source());
    }

    #[test]
    fn a_missing_or_damaged_index_file_is_assembled_again_once_from_the_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let server = SyncedStorage::new(dir.path()).server(SERVER, None);
        let mut store = server.chunks().unwrap();
        let index = index_of(tree());
        let state = saved(&index, &mut store, "\"e\"");
        let file = server.state("alice", "main");
        let opts = SearchOptions::new();
        let expected = rows(&search(&index, "", &opts));
        for damage in [None, Some(&b"not an index"[..])] {
            file.store_index(&state, &store).unwrap();
            match damage {
                None => std::fs::remove_file(file.index_path()).unwrap(),
                Some(bytes) => std::fs::write(file.index_path(), bytes).unwrap(),
            }
            let again = file.open_index(&server, &state, source()).unwrap();
            assert!(again.reassembled);
            assert_eq!(rows(&search(again.index.index(), "", &opts)), expected);
            // the file is whole again: nothing is assembled the next time
            assert!(
                !file
                    .open_index(&server, &state, source())
                    .unwrap()
                    .reassembled
            );
        }
        // no file and no Chunks: there is nothing to open
        std::fs::remove_file(file.index_path()).unwrap();
        for hash in store.list().unwrap() {
            store.delete(&hash).unwrap();
        }
        assert!(file.open_index(&server, &state, source()).is_err());
    }

    #[test]
    fn forgetting_a_state_removes_its_files_and_only_the_chunks_no_other_state_needs() {
        let dir = tempfile::tempdir().unwrap();
        let server = SyncedStorage::new(dir.path()).server(SERVER, None);
        let mut store = server.chunks().unwrap();
        let kept = saved(&index_of(tree()), &mut store, "\"a\"");
        let forgotten = saved(&index_of(bigger_tree()), &mut store, "\"b\"");
        let own: BTreeSet<_> = forgotten
            .live_hashes()
            .difference(&kept.live_hashes())
            .copied()
            .collect();
        assert!(!own.is_empty());
        assert!(forgotten.live_hashes().len() > own.len());
        // a Chunk another process just fetched and has not recorded in a state yet
        let (extra, stored) = bytes_for(b"fetched by a sync that is still running");
        store.put(extra, stored).unwrap();
        server.state("alice", "kept").save(&kept).unwrap();
        let file = server.state("bob", "gone");
        file.save(&forgotten).unwrap();
        file.store_index(&forgotten, &store).unwrap();

        assert_eq!(server.forget("bob", "gone").unwrap(), own.len());

        assert!(!file.path().exists() && !file.index_path().exists());
        let have: BTreeSet<_> = store.list().unwrap().into_iter().collect();
        let mut expected = kept.live_hashes();
        expected.insert(extra);
        assert_eq!(have, expected);
        // nothing to forget is not an error
        assert_eq!(server.forget("bob", "gone").unwrap(), 0);
    }

    #[test]
    fn a_state_of_a_newer_format_is_told_apart_and_stops_collection() {
        let dir = tempfile::tempdir().unwrap();
        let server = SyncedStorage::new(dir.path()).server(SERVER, None);
        let mut store = server.chunks().unwrap();
        let state = saved(&index_of(tree()), &mut store, "\"e\"");
        let (extra, stored) = bytes_for(b"maybe needed by the state of a newer build");
        store.put(extra, stored).unwrap();
        server.state("alice", "main").save(&state).unwrap();
        let newer = server.state("alice", "newer");
        for text in [r#"{"format": 2, "chunks": []}"#, r#"{"format": 99}"#] {
            std::fs::write(newer.path(), text).unwrap();
            assert!(
                matches!(newer.load(), Err(locate64_core::StateError::Unsupported)),
                "{text}"
            );
            // it may need Chunks: nothing is collected, nothing is forgotten
            assert_eq!(server.collect_garbage(Duration::ZERO), 0);
            assert_eq!(server.forget("alice", "main").unwrap(), 0);
            assert!(store.has(&extra).unwrap());
            server.state("alice", "main").save(&state).unwrap();
        }
        // anything else that is not a state of this format is damaged: it needs nothing
        let broken = r#"{"format": 1, "etag": null, "last_synced": 1, "folded_names": true, "chunk_list": {}}"#;
        for text in [
            "{not json",
            "[]",
            r#"{"other": 1}"#,
            r#"{"format": 0}"#,
            broken,
        ] {
            std::fs::write(newer.path(), text).unwrap();
            assert!(
                matches!(newer.load(), Err(locate64_core::StateError::Damaged)),
                "{text}"
            );
        }
        assert_eq!(server.collect_garbage(Duration::ZERO), 1);
    }

    #[test]
    fn an_index_file_written_with_other_folded_names_is_assembled_again() {
        let dir = tempfile::tempdir().unwrap();
        let server = SyncedStorage::new(dir.path()).server(SERVER, None);
        let mut store = server.chunks().unwrap();
        let index = transformed(accented_tree(), ASCII);
        let mut state = saved(&index, &mut store, "\"e\"");
        assert!(state.list.folded().is_some());
        let file = server.state("alice", "main");
        for (written, wanted) in [
            (FoldedNames::Include, FoldedNames::Skip),
            (FoldedNames::Skip, FoldedNames::Include),
        ] {
            state.folded_names = written;
            file.store_index(&state, &store).unwrap();
            assert!(
                !file
                    .open_index(&server, &state, source())
                    .unwrap()
                    .reassembled
            );
            // a crash left the file of the other choice behind
            state.folded_names = wanted;
            let opened = file.open_index(&server, &state, source()).unwrap();
            assert!(opened.reassembled);
            assert_eq!(
                opened.index.folded_names_not_synced(),
                wanted == FoldedNames::Skip
            );
        }
    }

    #[test]
    fn servers_and_users_keep_apart_but_a_servers_databases_share_one_chunk_store() {
        let dir = tempfile::tempdir().unwrap();
        let storage = SyncedStorage::new(dir.path());
        let pin = locate64_core::Fingerprint::parse(
            "00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF",
        )
        .unwrap();
        let a = storage.server(SERVER, None);
        let same = storage.server("https://NAS.example/", None);
        let pinned = storage.server(SERVER, Some(&pin));
        let other = storage.server("https://other.example", None);
        // the URL's spelling does not matter; the certificate and the host do
        assert_eq!(a.state("u", "d").path(), same.state("u", "d").path());
        for apart in [&pinned, &other] {
            assert_ne!(a.state("u", "d").path(), apart.state("u", "d").path());
        }
        assert_ne!(a.state("u", "d").path(), a.state("v", "d").path());
        assert_ne!(a.state("u", "d").path(), a.state("u", "e").path());

        let index = index_of(tree());
        let mut one = a.chunks().unwrap();
        let state = saved(&index, &mut one, "\"e\"");
        let hash = state.list.main()[0].hash;
        // another Database of the same Server finds the Chunk, another Server does not
        assert!(a.chunks().unwrap().has(&hash).unwrap());
        assert!(same.chunks().unwrap().has(&hash).unwrap());
        assert!(!pinned.chunks().unwrap().has(&hash).unwrap());
        assert!(!other.chunks().unwrap().has(&hash).unwrap());
    }

    #[test]
    fn collection_keeps_every_chunk_any_state_of_the_server_still_needs() {
        let dir = tempfile::tempdir().unwrap();
        let server = SyncedStorage::new(dir.path()).server(SERVER, None);
        let mut store = server.chunks().unwrap();
        let state = saved(&index_of(tree()), &mut store, "\"e\"");
        let all = state.live_hashes();
        assert!(all.len() > 1);
        // another User's state of another Database holds the Chunks too
        server.state("bob", "other").save(&state).unwrap();
        assert_eq!(server.collect_garbage(Duration::ZERO), 0);
        assert_eq!(store.list().unwrap().len(), all.len());
        // without any state they are all garbage
        server.state("bob", "other").delete().unwrap();
        assert_eq!(server.collect_garbage(Duration::ZERO), all.len());
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn a_damaged_state_file_needs_no_chunks_and_does_not_stop_collection_of_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let server = SyncedStorage::new(dir.path()).server(SERVER, None);
        let mut store = server.chunks().unwrap();
        let state = saved(&index_of(tree()), &mut store, "\"e\"");
        let file = server.state("alice", "main");
        file.save(&state).unwrap();
        std::fs::write(server.state("alice", "junk").path(), b"{not json").unwrap();
        assert!(matches!(
            server.state("alice", "junk").load(),
            Err(locate64_core::StateError::Damaged)
        ));
        assert_eq!(server.collect_garbage(Duration::ZERO), 0);
        assert_eq!(store.list().unwrap().len(), state.live_hashes().len());
    }
}

/// When a client syncs a Server's Databases by itself, and never twice at once
/// (`.scratch/export-sync/issues/09`).
mod automatic_sync {
    use locate64_core::{SyncCoordinator, SyncEvent, SyncProgress};

    fn coordinator() -> SyncCoordinator {
        SyncCoordinator::new([
            ("docs".to_string(), true),
            ("photos".to_string(), true),
            ("manual".to_string(), false),
        ])
    }

    #[test]
    fn start_up_syncs_the_databases_marked_automatic_and_only_those() {
        let mut c = coordinator();
        assert_eq!(c.start_up(), ["docs", "photos"]);
        assert!(c.is_running("docs") && c.is_running("photos"));
        assert!(!c.is_running("manual"));
    }

    #[test]
    fn marks_changed_in_the_config_add_and_drop_databases_and_keep_running_syncs() {
        let mut c = coordinator();
        assert!(c.index_updated("docs"));
        let added = c.set_marked([("docs".to_string(), false), ("videos".to_string(), true)]);
        assert_eq!(added, ["videos"]);
        assert!(c.is_running("docs"), "a staying Database keeps its sync");
        assert!(!c.requested("photos"), "no longer marked");
        assert!(c.index_updated("videos"));
        // docs is not automatic any more
        c.finished("docs");
        assert!(!c.index_updated("docs"));
    }

    #[test]
    fn marking_again_while_an_unmarked_sync_runs_coalesces_into_one_follow_up() {
        let mut c = coordinator();
        assert!(c.requested("docs"));
        c.set_marked([("photos".to_string(), true)]);
        assert!(c.is_running("docs"), "its sync still runs");
        assert!(!c.requested("docs"), "no longer marked: no new sync");
        let added = c.set_marked([("docs".to_string(), true)]);
        assert_eq!(added, ["docs"]);
        assert!(!c.requested("docs"), "one sync at a time");
        assert!(c.finished("docs"), "the trigger is one follow-up");
        assert!(!c.finished("docs"));
    }

    #[test]
    fn an_unmarked_database_is_forgotten_when_its_sync_ends() {
        let mut c = coordinator();
        assert!(c.requested("docs"));
        c.set_marked([]);
        assert!(!c.finished("docs"));
        assert!(!c.is_running("docs"));
        // a new mark after the end is a new Database: reported added, idle, startable
        assert_eq!(c.set_marked([("docs".to_string(), false)]), ["docs"]);
        assert!(!c.is_running("docs"));
        assert!(c.requested("docs"));
        c.set_marked([]);
        c.failed("docs");
        assert!(!c.requested("docs"), "gone, not an idle unmarked entry");
        assert_eq!(c.set_marked([("docs".to_string(), true)]), ["docs"]);
        assert!(c.requested("docs"));
    }

    #[test]
    fn a_follow_up_pending_at_unmark_time_is_dropped() {
        let mut c = coordinator();
        assert!(c.requested("docs"));
        assert!(!c.requested("docs"), "one follow-up is waiting");
        c.set_marked([]);
        assert!(!c.finished("docs"));
    }

    #[test]
    fn an_old_sync_that_fails_after_a_re_mark_leaves_the_database_marked_and_idle() {
        let mut c = coordinator();
        assert!(c.requested("docs"));
        c.set_marked([]);
        assert_eq!(c.set_marked([("docs".to_string(), true)]), ["docs"]);
        c.failed("docs");
        assert!(!c.is_running("docs"));
        assert!(c.requested("docs"), "still marked: the next trigger syncs");
    }

    #[test]
    fn index_updated_starts_one_sync_for_a_marked_database_and_none_for_others() {
        let mut c = coordinator();
        assert!(c.index_updated("docs"));
        assert!(c.is_running("docs"));
        assert!(!c.is_running("photos"), "only the announced Database");
        assert!(!c.index_updated("elsewhere"), "not marked: no sync");
        assert!(!c.is_running("elsewhere"));
        // marked, but not "sync automatically": the user starts it
        assert!(!c.index_updated("manual"));
        assert!(!c.is_running("manual"));
    }

    #[test]
    fn overlapping_triggers_coalesce_into_the_running_sync_and_one_follow_up() {
        let mut c = coordinator();
        assert!(c.index_updated("docs"));
        for _ in 0..3 {
            assert!(!c.index_updated("docs"), "one sync at a time");
        }
        assert!(!c.requested("docs"));
        // the one follow-up starts when the sync ends
        assert!(c.finished("docs"));
        assert!(c.is_running("docs"));
        assert!(!c.finished("docs"), "and no more than one");
        assert!(!c.is_running("docs"));
        // idle again: the next trigger starts at once
        assert!(c.index_updated("docs"));
    }

    #[test]
    fn a_start_up_sync_coalesces_with_an_index_updated_that_arrives_during_it() {
        let mut c = coordinator();
        assert_eq!(c.start_up(), ["docs", "photos"]);
        assert!(!c.index_updated("docs"));
        assert!(c.finished("docs"));
        assert!(!c.finished("docs"));
        assert!(!c.finished("photos"), "photos had no follow-up");
    }

    #[test]
    fn on_demand_syncs_any_marked_database_and_nothing_else() {
        let mut c = coordinator();
        assert!(c.requested("manual"));
        assert!(!c.requested("manual"), "already running");
        assert!(!c.requested("elsewhere"));
    }

    #[test]
    fn a_failed_sync_ends_without_a_follow_up() {
        let mut c = coordinator();
        assert!(c.index_updated("docs"));
        assert!(!c.index_updated("docs"));
        c.failed("docs");
        assert!(!c.is_running("docs"));
        assert!(c.index_updated("docs"), "a later trigger tries again");
    }

    fn planned(bytes: u64) -> SyncEvent {
        SyncEvent::Planned {
            needed_chunks: 4,
            needed_bytes: bytes,
            reused_chunks: 0,
            reused_bytes: 0,
        }
    }

    #[test]
    fn progress_is_the_share_of_the_needed_bytes_fetched() {
        let mut p = SyncProgress::new();
        assert_eq!(p.on(&planned(400)), Some(0));
        assert_eq!(p.on(&SyncEvent::Fetched { bytes: 100 }), Some(25));
        assert_eq!(p.on(&SyncEvent::Fetched { bytes: 100 }), Some(50));
        assert_eq!(
            p.on(&SyncEvent::Repairing {
                chunks: 1,
                bytes: 400
            }),
            Some(25),
            "repairs add to what is needed"
        );
        assert_eq!(p.on(&SyncEvent::Fetched { bytes: 600 }), Some(100));
        assert_eq!(
            p.on(&SyncEvent::Fetched { bytes: 50 }),
            None,
            "100 is the cap, said once"
        );
    }

    #[test]
    fn nothing_to_fetch_is_complete_and_unchanged_percentages_are_not_repeated() {
        let mut p = SyncProgress::new();
        assert_eq!(p.on(&planned(0)), Some(100));
        let mut p = SyncProgress::new();
        p.on(&planned(1000));
        assert_eq!(p.on(&SyncEvent::Fetched { bytes: 4 }), None, "still 0%");
        assert_eq!(p.on(&SyncEvent::Swapped { index_version: 2 }), None);
    }
}
