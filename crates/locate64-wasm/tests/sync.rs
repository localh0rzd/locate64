//! The sync engine of the browser build, tested natively over a memory Chunk
//! store: the same functions the `#[wasm_bindgen]` wrappers call.
use locate64_core::{ChunkHash, ChunkStore, IndexBuilder, MemoryChunkStore};
use locate64_wasm::sync::{Engine, collect_garbage_hex, live_hashes_of_state, refreshed_state};
use serde_json::{Value, json};

mod common;
use common::{dir, file, nested_server, parse, server, server_of, sync};

#[test]
fn a_sync_plans_fetches_swaps_and_the_index_is_searchable() {
    let server = server(1, &["alpha.txt", "beta.txt", "gamma.md"]);
    let mut engine = Engine::new();
    let mut session = engine
        .begin(
            "s|u|home",
            "https://nas.example",
            "home",
            &server.list.to_string(),
            None,
            false,
            Box::new(MemoryChunkStore::new()),
        )
        .unwrap();
    let planned = parse(session.planned());
    assert!(planned["needed_chunks"].as_u64().unwrap() > 0);
    assert_eq!(planned["percent"], 0);
    assert_eq!(planned["reused_chunks"], 0);
    drop(session);

    let done = sync(
        &mut engine,
        "s|u|home",
        &server,
        Box::new(MemoryChunkStore::new()),
    );
    assert_eq!(done["result"], "swapped");
    assert_eq!(done["report"]["index_version"], 1);
    // The state to persist: the Chunk list, its ETag and the time of the sync.
    let state: Value = serde_json::from_str(done["state"].as_str().unwrap()).unwrap();
    assert_eq!(state["last_synced"], 1_000);
    assert_eq!(state["etag"], "\"e1\"");

    let found = parse(
        engine
            .search("s|u|home", "txt", "\"ranked\"", 2_000, None, 10)
            .unwrap(),
    );
    let paths: Vec<&str> = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["/r/alpha.txt", "/r/beta.txt"]);
    assert_eq!(found["capped"], false);
}

#[test]
fn a_search_is_capped_at_the_limit_and_says_so() {
    let server = server(1, &["a1.txt", "a2.txt", "a3.txt"]);
    let mut engine = Engine::new();
    sync(&mut engine, "k", &server, Box::new(MemoryChunkStore::new()));
    let found = parse(engine.search("k", "txt", "\"ranked\"", 0, None, 2).unwrap());
    assert_eq!(found["hits"].as_array().unwrap().len(), 2);
    assert_eq!(found["capped"], true);
}

#[test]
fn a_search_of_a_source_without_a_synced_index_is_an_error() {
    let engine = Engine::new();
    let err = engine
        .search("nope", "x", "\"ranked\"", 0, None, 5)
        .unwrap_err();
    assert_eq!(err.kind, "no-index");
}

#[test]
fn a_second_sync_reuses_what_the_store_has() {
    let server = server(1, &["a.txt"]);
    let mut engine = Engine::new();
    // The store is shared by the two syncs: hand the same memory over twice.
    let shared = std::rc::Rc::new(std::cell::RefCell::new(MemoryChunkStore::new()));
    sync(&mut engine, "k", &server, Box::new(Shared(shared.clone())));
    let mut session = engine
        .begin(
            "k",
            "https://nas.example",
            "home",
            &server.list.to_string(),
            None,
            false,
            Box::new(Shared(shared)),
        )
        .unwrap();
    let planned = parse(session.planned());
    assert_eq!(planned["needed_chunks"], 0);
    assert!(planned["reused_chunks"].as_u64().unwrap() > 0);
}

#[test]
fn a_chunk_that_does_not_match_its_hash_is_rejected_and_never_stored() {
    let server = server(1, &["a.txt"]);
    let mut engine = Engine::new();
    let store = std::rc::Rc::new(std::cell::RefCell::new(MemoryChunkStore::new()));
    let mut session = engine
        .begin(
            "k",
            "https://nas.example",
            "home",
            &server.list.to_string(),
            None,
            false,
            Box::new(Shared(store.clone())),
        )
        .unwrap();
    let hex = session.missing().remove(0);
    let got = parse(session.accept(&hex, b"torn bytes").unwrap());
    assert_eq!(got["result"], "rejected");
    assert!(store.borrow().list().unwrap().is_empty());
    // A finish now says what is still missing; the old Synced index stays.
    let done = parse(session.finish(5).unwrap());
    assert_eq!(done["result"], "incomplete");
    assert!(engine.search("k", "a", "\"ranked\"", 0, None, 5).is_err());
}

#[test]
fn a_torn_chunk_in_the_store_is_repaired_not_trusted() {
    let server = server(1, &["a.txt"]);
    let mut engine = Engine::new();
    let store = std::rc::Rc::new(std::cell::RefCell::new(MemoryChunkStore::new()));
    sync(&mut engine, "k", &server, Box::new(Shared(store.clone())));
    // A tab killed mid-write left half a Chunk under its (right) name.
    let victim = store.borrow().list().unwrap()[0];
    let whole = store.borrow().get(&victim).unwrap().unwrap();
    store
        .borrow_mut()
        .put(victim, whole[..whole.len() / 2].to_vec())
        .unwrap();

    let mut session = engine
        .begin(
            "k2",
            "https://nas.example",
            "home",
            &server.list.to_string(),
            None,
            false,
            Box::new(Shared(store.clone())),
        )
        .unwrap();
    assert_eq!(
        session.missing().len(),
        0,
        "the name alone passes as stored"
    );
    let answer = parse(session.finish(9).unwrap());
    assert_eq!(answer["result"], "repair");
    let hashes = answer["hashes"].as_array().unwrap();
    assert_eq!(hashes[0], victim.to_hex());
    for hex in hashes {
        let hash = ChunkHash::from_hex(hex.as_str().unwrap()).unwrap();
        let bytes = server.chunks.get(&hash).unwrap().unwrap();
        session.accept(hex.as_str().unwrap(), &bytes).unwrap();
    }
    assert_eq!(parse(session.finish(9).unwrap())["result"], "swapped");
    assert_eq!(
        parse(
            engine
                .search("k2", "a.txt", "\"ranked\"", 0, None, 5)
                .unwrap()
        )["hits"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_restore_loads_the_saved_state_from_the_chunks_without_the_network() {
    let server = server(3, &["a.txt", "b.txt"]);
    let mut engine = Engine::new();
    let store = std::rc::Rc::new(std::cell::RefCell::new(MemoryChunkStore::new()));
    let done = sync(&mut engine, "k", &server, Box::new(Shared(store.clone())));
    let state = done["state"].as_str().unwrap().to_string();

    let mut fresh = Engine::new(); // a new tab
    let restored = parse(
        fresh
            .restore(
                "k",
                "https://nas.example",
                "home",
                &state,
                &mut Shared(store.clone()),
            )
            .unwrap(),
    );
    assert_eq!(restored["status"], "restored");
    assert_eq!(restored["last_synced"], 1_000);
    assert_eq!(restored["etag"], "\"e1\"");
    assert_eq!(
        parse(fresh.search("k", "txt", "\"ranked\"", 0, None, 5).unwrap())["hits"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn a_refreshed_state_changes_only_last_synced_even_with_a_version_above_2_pow_53() {
    const VERSION: u64 = 3_145_560_900_900_142_112;
    let server = server(VERSION, &["a.txt", "b.txt"]);
    let mut engine = Engine::new();
    let store = std::rc::Rc::new(std::cell::RefCell::new(MemoryChunkStore::new()));
    let done = sync(&mut engine, "k", &server, Box::new(Shared(store.clone())));
    let state = done["state"].as_str().unwrap().to_string();
    assert!(state.contains(&VERSION.to_string()));

    let refreshed = refreshed_state(&state, 7_777).expect("refreshed");
    assert_eq!(
        refreshed,
        state.replace("\"last_synced\":1000", "\"last_synced\":7777")
    );

    let mut fresh = Engine::new();
    let restored = parse(
        fresh
            .restore(
                "k",
                "https://nas.example",
                "home",
                &refreshed,
                &mut Shared(store),
            )
            .unwrap(),
    );
    assert_eq!(restored["status"], "restored");
    assert_eq!(restored["last_synced"], 7_777);
    assert_eq!(restored["index_version"], VERSION);
}

#[test]
fn a_refreshed_state_keeps_fields_it_does_not_know() {
    let server = server(1, &["a.txt"]);
    let mut engine = Engine::new();
    let done = sync(&mut engine, "k", &server, Box::new(MemoryChunkStore::new()));
    let mut state: Value = serde_json::from_str(done["state"].as_str().unwrap()).unwrap();
    state["from_a_later_build"] = json!({"n": 18_446_744_073_709_551_615u64});
    let refreshed: Value =
        serde_json::from_str(&refreshed_state(&state.to_string(), 5).unwrap()).unwrap();
    assert_eq!(refreshed["from_a_later_build"], state["from_a_later_build"]);
    assert_eq!(refreshed["last_synced"], 5);
}

#[test]
fn a_state_that_does_not_parse_is_not_refreshed() {
    assert_eq!(refreshed_state("{", 1), None);
}

#[test]
fn a_restore_of_chunks_the_browser_evicted_says_evicted() {
    let server = server(3, &["a.txt"]);
    let mut engine = Engine::new();
    let store = std::rc::Rc::new(std::cell::RefCell::new(MemoryChunkStore::new()));
    let done = sync(&mut engine, "k", &server, Box::new(Shared(store.clone())));
    let state = done["state"].as_str().unwrap().to_string();
    let some = store.borrow().list().unwrap()[0];
    store.borrow_mut().delete(&some).unwrap();

    let mut fresh = Engine::new();
    let restored = parse(
        fresh
            .restore(
                "k",
                "https://nas.example",
                "home",
                &state,
                &mut Shared(store),
            )
            .unwrap(),
    );
    assert_eq!(restored["status"], "evicted");
    assert!(fresh.search("k", "a", "\"ranked\"", 0, None, 5).is_err());
}

#[test]
fn a_restore_with_a_chunk_of_bad_bytes_or_a_rounded_version_says_damaged() {
    const VERSION: u64 = 3_145_560_900_900_142_112;
    let server = server(VERSION, &["a.txt", "b.txt"]);
    let mut engine = Engine::new();
    let store = std::rc::Rc::new(std::cell::RefCell::new(MemoryChunkStore::new()));
    let done = sync(&mut engine, "k", &server, Box::new(Shared(store.clone())));
    let state = done["state"].as_str().unwrap().to_string();

    // The same state with the version a JavaScript round trip leaves.
    let rounded = state.replace(&VERSION.to_string(), "3145560900900142000");
    assert_ne!(rounded, state);
    let answer = parse(
        Engine::new()
            .restore(
                "k",
                "https://nas.example",
                "home",
                &rounded,
                &mut Shared(store.clone()),
            )
            .unwrap(),
    );
    assert_eq!(answer["status"], "damaged");

    // A Chunk whose bytes are not its own.
    let victim = store.borrow().list().unwrap()[0];
    store.borrow_mut().put(victim, b"not it".to_vec()).unwrap();
    let answer = parse(
        Engine::new()
            .restore(
                "k",
                "https://nas.example",
                "home",
                &state,
                &mut Shared(store),
            )
            .unwrap(),
    );
    assert_eq!(answer["status"], "damaged");
}

#[test]
fn a_restore_of_a_state_that_does_not_parse_says_damaged() {
    let mut engine = Engine::new();
    let mut store = MemoryChunkStore::new();
    for bad in ["", "{\"format\":1,\"etag\":nu", "[]", "{\"format\":99}"] {
        let got = parse(
            engine
                .restore("k", "https://nas.example", "home", bad, &mut store)
                .unwrap(),
        );
        assert_eq!(got["status"], "damaged", "{bad:?}");
    }
}

#[test]
fn forget_drops_the_index_of_one_slot_and_forget_prefix_a_whole_user() {
    let server = server(1, &["a.txt"]);
    let mut engine = Engine::new();
    for slot in ["srv|alice|home", "srv|alice|docs", "srv|bob|home"] {
        sync(
            &mut engine,
            slot,
            &server,
            Box::new(MemoryChunkStore::new()),
        );
    }
    engine.forget("srv|alice|home");
    assert!(
        engine
            .search("srv|alice|home", "a", "\"ranked\"", 0, None, 5)
            .is_err()
    );
    engine.forget_prefix("srv|alice|");
    assert!(
        engine
            .search("srv|alice|docs", "a", "\"ranked\"", 0, None, 5)
            .is_err()
    );
    // Bob's index is Bob's: another User's wipe does not touch it.
    assert!(
        engine
            .search("srv|bob|home", "a", "\"ranked\"", 0, None, 5)
            .is_ok()
    );
}

#[test]
fn garbage_collection_keeps_the_live_chunks_of_the_state_and_removes_the_rest() {
    let server = server(1, &["a.txt"]);
    let mut engine = Engine::new();
    let store = std::rc::Rc::new(std::cell::RefCell::new(MemoryChunkStore::new()));
    let done = sync(&mut engine, "k", &server, Box::new(Shared(store.clone())));
    let state = done["state"].as_str().unwrap();
    let orphan = ChunkHash::of(b"left over from a cancelled sync");
    store.borrow_mut().put(orphan, b"x".to_vec()).unwrap();

    let live = live_hashes_of_state(state).expect("live");
    assert!(!live.contains(&orphan.to_hex()));
    let removed = collect_garbage_hex(&mut Shared(store.clone()), &live, 0);
    assert_eq!(removed, 1);
    assert!(!store.borrow().has(&orphan).unwrap());
    for hex in &live {
        assert!(
            store
                .borrow()
                .has(&ChunkHash::from_hex(hex).unwrap())
                .unwrap()
        );
    }
}

#[test]
fn a_chunk_not_in_the_list_is_an_error_not_stored() {
    let server = server(1, &["a.txt"]);
    let mut engine = Engine::new();
    let mut session = engine
        .begin(
            "k",
            "https://nas.example",
            "home",
            &server.list.to_string(),
            None,
            false,
            Box::new(MemoryChunkStore::new()),
        )
        .unwrap();
    let stranger = ChunkHash::of(b"nobody asked").to_hex();
    let err = session.accept(&stranger, b"nobody asked").unwrap_err();
    assert_eq!(err.kind, "other");
}

#[test]
fn an_unsupported_format_stops_before_anything_is_fetched() {
    let mut list = server(1, &["a.txt"]).list;
    list["format_version"] = json!(999);
    let mut engine = Engine::new();
    let err = engine
        .begin(
            "k",
            "https://nas.example",
            "home",
            &list.to_string(),
            None,
            false,
            Box::new(MemoryChunkStore::new()),
        )
        .err()
        .expect("refused");
    assert_eq!(err.kind, "unsupported-format");
    assert_eq!(err.message.id, "sync-error-unsupported-format");
}

#[test]
fn the_http_mapping_tells_withdrawn_from_gone_from_network() {
    use locate64_wasm::sync::{read_chunk_reply_kind, read_list_reply_json};
    let server = server(1, &["a.txt"]);
    let body = server.list.to_string();
    let fresh = parse(read_list_reply_json(
        200,
        Some("\"e\"".into()),
        body.as_bytes(),
    ));
    assert_eq!(fresh["result"], "fresh");
    assert_eq!(fresh["etag"], "\"e\"");
    assert!(fresh["list"].is_string());
    assert_eq!(
        parse(read_list_reply_json(304, None, b""))["result"],
        "not-modified"
    );
    assert_eq!(
        parse(read_list_reply_json(404, None, b""))["kind"],
        "access-withdrawn"
    );
    assert_eq!(
        parse(read_list_reply_json(403, None, b""))["kind"],
        "access-withdrawn"
    );
    assert_eq!(
        parse(read_list_reply_json(500, None, b""))["kind"],
        "network"
    );
    assert_eq!(read_chunk_reply_kind(200), "ok");
    assert_eq!(read_chunk_reply_kind(410), "version-gone");
    assert_eq!(read_chunk_reply_kind(404), "version-gone");
    assert_eq!(read_chunk_reply_kind(503), "network");
}

/// A memory store two syncs (or tabs) share.
struct Shared(std::rc::Rc<std::cell::RefCell<MemoryChunkStore>>);

impl ChunkStore for Shared {
    fn has(&self, h: &ChunkHash) -> Result<bool, locate64_core::ChunkStoreError> {
        self.0.borrow().has(h)
    }
    fn get(&self, h: &ChunkHash) -> Result<Option<Vec<u8>>, locate64_core::ChunkStoreError> {
        self.0.borrow().get(h)
    }
    fn put(&mut self, h: ChunkHash, b: Vec<u8>) -> Result<(), locate64_core::ChunkStoreError> {
        self.0.borrow_mut().put(h, b)
    }
    fn delete(&mut self, h: &ChunkHash) -> Result<(), locate64_core::ChunkStoreError> {
        self.0.borrow_mut().delete(h)
    }
    fn list(&self) -> Result<Vec<ChunkHash>, locate64_core::ChunkStoreError> {
        self.0.borrow().list()
    }
    fn list_idle(
        &self,
        i: std::time::Duration,
    ) -> Result<Vec<ChunkHash>, locate64_core::ChunkStoreError> {
        self.0.borrow().list_idle(i)
    }
}

#[test]
fn a_session_names_every_chunk_its_index_is_made_of_not_only_the_missing_ones() {
    let server = server(1, &["alpha.txt", "beta.txt"]);
    let mut engine = Engine::new();
    let store = MemoryChunkStore::new();
    let mut session = engine
        .begin(
            "s|u|home",
            "https://nas.example",
            "home",
            &server.list.to_string(),
            None,
            false,
            Box::new(store),
        )
        .unwrap();
    let live = session.live();
    assert!(!live.is_empty());
    assert_eq!(
        session.missing().len(),
        live.len(),
        "an empty store misses all of them"
    );
    let done = {
        for hex in session.missing() {
            let bytes = server
                .chunks
                .get(&ChunkHash::from_hex(&hex).unwrap())
                .unwrap()
                .unwrap();
            session.accept(&hex, &bytes).unwrap();
        }
        parse(session.finish(1).unwrap())
    };
    // The state's live Chunks are the same set.
    let mut from_state = live_hashes_of_state(done["state"].as_str().unwrap()).unwrap();
    from_state.sort();
    let mut live = live;
    live.sort();
    assert_eq!(live, from_state);
    // A second session over a full store still lists them all while missing none.
    let again = engine
        .begin(
            "s|u|home",
            "https://nas.example",
            "home",
            &server.list.to_string(),
            None,
            false,
            Box::new(MemoryChunkStore::new()),
        )
        .unwrap();
    assert_eq!(again.live().len(), from_state.len());
}

#[test]
fn the_worker_takes_its_limits_from_the_core_and_the_engine() {
    // what the page shares with the native client: how long unreferenced Chunks are kept, how often a
    // sync repairs stored Chunks, and which state layout is current (a later one is a newer build's)
    assert_eq!(locate64_wasm::sync::GC_GRACE_SECS, 3600);
    assert_eq!(locate64_wasm::sync::REPAIR_ROUNDS, 2);
    assert_eq!(locate64_wasm::sync::STATE_FORMAT, 1);
}

/// `(path, folder_size, entry_count)` of every Hit of `type:dir`, by path.
fn dir_totals(engine: &Engine, slot: &str) -> Vec<(String, Value, Value)> {
    let found = parse(
        engine
            .search(slot, "type:dir", "\"ranked\"", 0, None, 10)
            .unwrap(),
    );
    let mut rows: Vec<_> = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| {
            (
                h["path"].as_str().unwrap().to_string(),
                h["folder_size"].clone(),
                h["entry_count"].clone(),
            )
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows
}

fn expected_totals() -> Vec<(String, Value, Value)> {
    vec![
        ("/r".into(), json!(31), json!(5)),
        ("/r/empty".into(), json!(0), json!(0)),
        ("/r/sub".into(), json!(30), json!(2)),
    ]
}

#[test]
fn a_synced_index_gives_directory_hits_their_folder_size_and_entry_count() {
    let server = nested_server();
    let mut engine = Engine::new();
    sync(&mut engine, "k", &server, Box::new(MemoryChunkStore::new()));
    assert_eq!(dir_totals(&engine, "k"), expected_totals());

    // A file Hit has neither.
    let found = parse(
        engine
            .search("k", "a.dat", "\"ranked\"", 0, None, 5)
            .unwrap(),
    );
    assert_eq!(found["hits"][0]["folder_size"], Value::Null);
    assert_eq!(found["hits"][0]["entry_count"], Value::Null);
}

#[test]
fn a_restored_index_has_folder_sizes_without_the_network() {
    let server = nested_server();
    let mut engine = Engine::new();
    let store = std::rc::Rc::new(std::cell::RefCell::new(MemoryChunkStore::new()));
    let done = sync(&mut engine, "k", &server, Box::new(Shared(store.clone())));
    let state = done["state"].as_str().unwrap().to_string();

    // A new tab with the Server unreachable: only the stored Chunks exist.
    drop(server);
    let mut fresh = Engine::new();
    let restored = parse(
        fresh
            .restore(
                "k",
                "https://nas.example",
                "home",
                &state,
                &mut Shared(store),
            )
            .unwrap(),
    );
    assert_eq!(restored["status"], "restored");
    assert_eq!(dir_totals(&fresh, "k"), expected_totals());
}

#[test]
fn a_second_sync_recomputes_folder_sizes_for_the_new_index() {
    let server = nested_server();
    let mut engine = Engine::new();
    sync(&mut engine, "k", &server, Box::new(MemoryChunkStore::new()));

    let mut builder = IndexBuilder::new().version(2);
    builder.add(dir("/r"));
    builder.add(dir("/r/sub"));
    builder.add(file("/r/sub/a.dat", 100));
    let second = server_of(builder);
    sync(&mut engine, "k", &second, Box::new(MemoryChunkStore::new()));
    assert_eq!(
        dir_totals(&engine, "k"),
        vec![
            ("/r".into(), json!(100), json!(2)),
            ("/r/sub".into(), json!(100), json!(1)),
        ]
    );
}
