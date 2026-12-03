//! Fixture "Servers" shared by the wasm crate's tests.
#![allow(dead_code)] // each test binary uses a part
use locate64_core::{
    ChunkHash, ChunkStore, Entry, EntryKind, IndexBuilder, MemoryChunkStore, RuleSet,
};
use locate64_wasm::sync::Engine;
use serde_json::Value;

pub fn file(path: &str, size: u64) -> Entry {
    Entry {
        published_path: path.into(),
        kind: EntryKind::File,
        size,
        mtime: 5,
        btime: None,
        flags: Default::default(),
    }
}

pub fn dir(path: &str) -> Entry {
    Entry {
        kind: EntryKind::Dir,
        size: 0,
        ..file(path, 0)
    }
}

/// A "Server": its Chunks and the Chunk list (JSON) of a fixture Database.
pub struct Server {
    pub chunks: MemoryChunkStore,
    pub list: Value,
}

pub fn server(version: u64, names: &[&str]) -> Server {
    let mut builder = IndexBuilder::new().version(version);
    builder.add(dir("/r"));
    for (i, name) in names.iter().enumerate() {
        builder.add(file(&format!("/r/{name}"), i as u64 + 1));
    }
    server_of(builder)
}

pub fn parse(s: String) -> Value {
    serde_json::from_str(&s).unwrap()
}

/// Runs a whole sync of `server` into `store`; returns the finish answer.
pub fn sync(engine: &mut Engine, slot: &str, server: &Server, store: Box<dyn ChunkStore>) -> Value {
    let mut session = engine
        .begin(
            slot,
            "https://nas.example",
            "home",
            &server.list.to_string(),
            Some("\"e1\"".into()),
            false,
            store,
        )
        .expect("begin");
    let mut last = None;
    for hex in session.missing() {
        let hash = ChunkHash::from_hex(&hex).unwrap();
        let bytes = server.chunks.get(&hash).unwrap().unwrap();
        let got = parse(session.accept(&hex, &bytes).expect("accept"));
        assert_eq!(got["result"], "stored");
        last = got["percent"].as_u64().or(last);
    }
    assert!(
        last.is_none_or(|p| p == 100),
        "the last Chunk completes the progress"
    );
    parse(session.finish(1_000).expect("finish"))
}

/// The fixture Database of `builder`'s Entries, exported under `/r` and chunked.
pub fn server_of(builder: IndexBuilder) -> Server {
    let index = locate64_core::Index::load(builder.build().unwrap()).unwrap();
    let export = index.export(&RuleSet::new().allow("/r").unwrap()).unwrap();
    let mut chunks = MemoryChunkStore::new();
    let list = export.chunk(&mut chunks).unwrap();
    Server {
        chunks,
        list: list.to_json(),
    }
}

/// A "Server" whose Database holds `/r`, `/r/sub` (files of 10 and 20 bytes),
/// `/r/empty` and a 1 byte `/r/top.bin`. Folder sizes are not in the Export.
pub fn nested_server() -> Server {
    let mut builder = IndexBuilder::new().version(1);
    builder.add(dir("/r"));
    builder.add(dir("/r/empty"));
    builder.add(dir("/r/sub"));
    builder.add(file("/r/sub/a.dat", 10));
    builder.add(file("/r/sub/b.dat", 20));
    builder.add(file("/r/top.bin", 1));
    server_of(builder)
}
