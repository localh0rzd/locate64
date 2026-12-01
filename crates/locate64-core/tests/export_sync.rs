//! Export round trip: fixture tree + Rule set -> Export -> Chunks -> Synced
//! index -> Query -> Hits (`.scratch/export-sync/issues/01`).
use crate::common;
use common::*;
use locate64_core::{
    AssembleError, ChunkList, ChunkRef, ChunkStore, Chunker, Databases, Direction, FixedChunker,
    Hit, Index, MemoryChunkStore, Order, Query, RuleSet, SearchContext, SearchOptions,
    SearchWarning, SortKey, SyncedIndex, SyncedSource, decompress_chunk, server_source_id,
};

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
