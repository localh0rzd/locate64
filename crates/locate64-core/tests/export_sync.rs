//! Export round trip: fixture tree + Rule set -> Export -> Chunks -> Synced
//! index -> Query -> Hits (`.scratch/export-sync/issues/01`).
use crate::common;
use common::*;
use locate64_core::{
    AssembleError, ChunkHash, ChunkList, ChunkRef, ChunkStore, Chunker, ContentDefinedChunker,
    Databases, Direction, FoldedNames, Hit, Index, MemoryChunkStore, Order, Query, RuleSet,
    SearchContext, SearchOptions, SearchWarning, SortKey, SyncedIndex, SyncedSource,
    decompress_chunk, server_source_id,
};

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
