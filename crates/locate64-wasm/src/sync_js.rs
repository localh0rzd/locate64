//! `wasm-bindgen` wrappers of [`crate::sync`]: the sync engine and its Chunk
//! store backend as the Worker sees them. Every structured argument and result
//! is a JSON string; errors throw an `Error` whose message is the
//! [`EngineError`](crate::sync::EngineError) JSON.

use crate::sync::{self, Engine, EngineError, Session};
use locate64_core::{ChunkHash, ChunkStore, ChunkStoreError};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// The Worker's Chunk store: synchronous methods over OPFS sync access
    /// handles it opened beforehand. `has` and `list` answer from a snapshot
    /// taken under the Web Lock.
    pub type Backend;

    #[wasm_bindgen(method, catch)]
    fn has(this: &Backend, hex: &str) -> Result<bool, JsValue>;
    #[wasm_bindgen(method, catch)]
    fn get(this: &Backend, hex: &str) -> Result<Option<Vec<u8>>, JsValue>;
    #[wasm_bindgen(method, catch)]
    fn put(this: &Backend, hex: &str, bytes: &[u8]) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch)]
    fn remove(this: &Backend, hex: &str) -> Result<(), JsValue>;
    /// A JSON array of hashes (hex).
    #[wasm_bindgen(method, catch)]
    fn list(this: &Backend) -> Result<String, JsValue>;
    /// A JSON array of the hashes untouched for `secs` seconds.
    #[wasm_bindgen(method, catch, js_name = listIdle)]
    fn list_idle(this: &Backend, secs: f64) -> Result<String, JsValue>;
}

fn store_error(e: JsValue) -> ChunkStoreError {
    ChunkStoreError(e.as_string().unwrap_or_else(|| format!("{e:?}")))
}

/// A [`ChunkStore`] over the JS [`Backend`].
struct JsChunkStore(Backend);

fn hex_list(json: &str) -> Result<Vec<ChunkHash>, ChunkStoreError> {
    let names: Vec<String> =
        serde_json::from_str(json).map_err(|e| ChunkStoreError(e.to_string()))?;
    Ok(names
        .iter()
        .filter_map(|n| ChunkHash::from_hex(n))
        .collect())
}

impl ChunkStore for JsChunkStore {
    fn has(&self, hash: &ChunkHash) -> Result<bool, ChunkStoreError> {
        self.0.has(&hash.to_hex()).map_err(store_error)
    }
    fn get(&self, hash: &ChunkHash) -> Result<Option<Vec<u8>>, ChunkStoreError> {
        self.0.get(&hash.to_hex()).map_err(store_error)
    }
    fn put(&mut self, hash: ChunkHash, compressed: Vec<u8>) -> Result<(), ChunkStoreError> {
        self.0.put(&hash.to_hex(), &compressed).map_err(store_error)
    }
    fn delete(&mut self, hash: &ChunkHash) -> Result<(), ChunkStoreError> {
        self.0.remove(&hash.to_hex()).map_err(store_error)
    }
    fn list(&self) -> Result<Vec<ChunkHash>, ChunkStoreError> {
        hex_list(&self.0.list().map_err(store_error)?)
    }
    fn list_idle(&self, idle: std::time::Duration) -> Result<Vec<ChunkHash>, ChunkStoreError> {
        hex_list(&self.0.list_idle(idle.as_secs_f64()).map_err(store_error)?)
    }
}

fn js_error(e: EngineError) -> JsError {
    JsError::new(&e.to_json())
}

/// The Synced indexes loaded in the Worker.
#[wasm_bindgen(js_name = SyncEngine)]
pub struct JsEngine(Engine);

#[wasm_bindgen(js_class = SyncEngine)]
impl JsEngine {
    #[wasm_bindgen(constructor)]
    pub fn new() -> JsEngine {
        JsEngine(Engine::new())
    }

    /// Starts a sync to the Chunk list `list_json` (the `list` of
    /// `readListReply`).
    #[allow(clippy::too_many_arguments)]
    pub fn begin(
        &mut self,
        slot: &str,
        server_url: &str,
        database: &str,
        list_json: &str,
        etag: Option<String>,
        folded_names: bool,
        backend: Backend,
    ) -> Result<SyncSession, JsError> {
        self.0
            .begin(
                slot,
                server_url,
                database,
                list_json,
                etag,
                folded_names,
                Box::new(JsChunkStore(backend)),
            )
            .map(SyncSession)
            .map_err(js_error)
    }

    /// Loads a saved state's Synced index from the Chunks (JSON `{status, ...}`).
    pub fn restore(
        &mut self,
        slot: &str,
        server_url: &str,
        database: &str,
        state_json: &str,
        backend: Backend,
    ) -> Result<String, JsError> {
        self.0
            .restore(
                slot,
                server_url,
                database,
                state_json,
                &mut JsChunkStore(backend),
            )
            .map_err(js_error)
    }

    /// Drops one slot's Synced index from memory.
    pub fn forget(&mut self, slot: &str) {
        self.0.forget(slot);
    }

    /// Drops every slot that starts with `prefix`.
    #[wasm_bindgen(js_name = forgetPrefix)]
    pub fn forget_prefix(&mut self, prefix: &str) {
        self.0.forget_prefix(prefix);
    }

    /// Whether the slot has a Synced index in memory.
    #[wasm_bindgen(js_name = isLoaded)]
    pub fn is_loaded(&self, slot: &str) -> bool {
        self.0.is_loaded(slot)
    }

    /// `{hits, capped}` (JSON): the slot's Hits for `query`, at most `limit`.
    /// `now` is Unix seconds, `zone` an IANA name.
    pub fn search(
        &self,
        slot: &str,
        query: &str,
        order_json: &str,
        now: f64,
        zone: Option<String>,
        limit: usize,
    ) -> Result<String, JsError> {
        self.0
            .search(slot, query, order_json, now as i64, zone.as_deref(), limit)
            .map_err(js_error)
    }
}

impl Default for JsEngine {
    fn default() -> Self {
        JsEngine::new()
    }
}

/// One sync.
#[wasm_bindgen]
pub struct SyncSession(Session);

#[wasm_bindgen]
impl SyncSession {
    /// `{needed_chunks, needed_bytes, reused_chunks, reused_bytes}` (JSON).
    pub fn planned(&mut self) -> String {
        self.0.planned()
    }

    /// Every Chunk the Synced index is made of (hex).
    pub fn live(&self) -> Vec<String> {
        self.0.live()
    }

    /// The hashes (hex) to fetch.
    pub fn missing(&self) -> Vec<String> {
        self.0.missing()
    }

    /// Hands over a fetched Chunk (JSON `{result: stored|rejected|already}`).
    pub fn accept(&mut self, hex: &str, bytes: &[u8]) -> Result<String, JsError> {
        self.0.accept(hex, bytes).map_err(js_error)
    }

    /// Assembles and swaps (JSON `{result: swapped|incomplete|repair, ...}`).
    pub fn finish(&mut self, now: f64) -> Result<String, JsError> {
        self.0.finish(now as u64).map_err(js_error)
    }
}

/// Maps the Chunk list's answer (JSON `{result: fresh|not-modified|error, ...}`).
#[wasm_bindgen(js_name = readListReply)]
pub fn read_list_reply(status: u16, etag: Option<String>, body: &[u8]) -> String {
    sync::read_list_reply_json(status, etag, body)
}

/// What a Chunk request's status means: `ok`, `version-gone` or `network`.
#[wasm_bindgen(js_name = readChunkReplyKind)]
pub fn read_chunk_reply_kind(status: u16) -> String {
    sync::read_chunk_reply_kind(status).into()
}

/// The path (below the base) of a Database's Chunk list.
#[wasm_bindgen(js_name = exportPath)]
pub fn export_path(database: &str) -> String {
    locate64_core::export_path(database)
}

/// The path of a Chunk.
#[wasm_bindgen(js_name = chunkPath)]
pub fn chunk_path(hex: &str) -> Result<String, JsError> {
    ChunkHash::from_hex(hex)
        .map(|h| locate64_core::chunk_path(&h))
        .ok_or_else(|| JsError::new("not a Chunk hash"))
}

/// The Chunks (hex) a saved state needs; throws when it does not parse.
#[wasm_bindgen(js_name = liveHashes)]
pub fn live_hashes(state_json: &str) -> Result<Vec<String>, JsError> {
    sync::live_hashes_of_state(state_json).ok_or_else(|| JsError::new("damaged state"))
}

/// The saved state with a new `last_synced` (Unix seconds) and nothing else
/// changed; throws when it does not parse.
#[wasm_bindgen(js_name = refreshedState)]
pub fn refreshed_state(state_json: &str, last_synced: f64) -> Result<String, JsError> {
    sync::refreshed_state(state_json, last_synced as u64)
        .ok_or_else(|| JsError::new("damaged state"))
}

/// Removes the Chunks of `backend` that are not in `live` and were untouched
/// for `grace_secs`; how many went.
#[wasm_bindgen(js_name = collectGarbage)]
pub fn collect_garbage(backend: Backend, live: Vec<String>, grace_secs: f64) -> usize {
    sync::collect_garbage_hex(&mut JsChunkStore(backend), &live, grace_secs as u64)
}

/// The most Hits a local search returns.
#[wasm_bindgen(js_name = localHitLimit)]
pub fn local_hit_limit() -> usize {
    sync::SEARCH_LIMIT
}

/// How long (seconds) Chunks nothing refers to are kept before collection.
#[wasm_bindgen(js_name = gcGraceSecs)]
pub fn gc_grace_secs() -> f64 {
    sync::GC_GRACE_SECS as f64
}

/// How many times a sync repairs stored Chunks before it gives up.
#[wasm_bindgen(js_name = repairRounds)]
pub fn repair_rounds() -> usize {
    sync::REPAIR_ROUNDS
}

/// The current layout version of the saved state; a larger one was written by a newer build.
#[wasm_bindgen(js_name = stateFormat)]
pub fn state_format() -> f64 {
    sync::STATE_FORMAT as f64
}
