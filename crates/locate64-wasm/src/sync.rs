//! The Export sync engine of the browser build, as plain Rust the tests call
//! natively; `sync_js` wraps it for `wasm-bindgen`.
//!
//! The engine has no I/O. The Worker fetches (`fetch`), the Chunk store is
//! whatever implements `ChunkStore` (the OPFS backend in the browser, a memory
//! store in tests), and every decision about what a sync needs and whether a
//! Chunk is whole is `locate64_core::SyncPlan`'s. A Synced index lives here
//! only as a [`SyncState`] per slot (a key naming Server, User and Database);
//! what is persisted is the saved state JSON a finished sync hands back.

use locate64_core::search_window::LOCAL_HIT_LIMIT;
use locate64_core::{
    Accepted, ChunkHash, ChunkList, ChunkStore, Databases, FetchError, Finished, FoldedNames,
    HttpReply, ListReply, Message, Order, Query, QueryZone, SearchContext, SearchOptions,
    SyncError, SyncEvent, SyncPlan, SyncProgress, SyncState, SyncedSource, collect_garbage,
    read_list_reply,
};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

/// The layout version of the saved state, the same as the native client's.
pub const STATE_FORMAT: u64 = 1;

/// How long a Chunk nothing refers to is kept before collection may remove it (the core's).
pub const GC_GRACE_SECS: u64 = locate64_core::DEFAULT_GC_GRACE.as_secs();

/// How many times one sync repairs stored Chunks that went bad (the core's).
pub const REPAIR_ROUNDS: usize = locate64_core::REPAIR_ROUNDS;

/// Why an engine call failed: a `kind` the Worker acts on and the `message`
/// the page shows.
#[derive(Debug)]
pub struct EngineError {
    /// `network`, `access-withdrawn`, `version-gone`, `unsupported-format`,
    /// `corrupt-chunk`, `store`, `assemble`, `no-index`, `invalid` or `other`.
    pub kind: &'static str,
    pub message: Message,
}

impl EngineError {
    fn invalid() -> EngineError {
        EngineError {
            kind: "invalid",
            message: Message::plain("sync-error-source"),
        }
    }

    /// `{"kind", "message": {"id", "args"}}`.
    pub fn to_json(&self) -> String {
        json!({"kind": self.kind, "message": self.message}).to_string()
    }
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_json())
    }
}

fn fetch_kind(e: &FetchError) -> &'static str {
    match e {
        FetchError::Network(_) => "network",
        FetchError::AccessWithdrawn => "access-withdrawn",
        FetchError::VersionGone => "version-gone",
    }
}

impl From<SyncError> for EngineError {
    fn from(e: SyncError) -> EngineError {
        let kind = match &e {
            SyncError::Source(f) | SyncError::Fetch(f) => fetch_kind(f),
            SyncError::UnsupportedFormat { .. } => "unsupported-format",
            SyncError::CorruptChunk(_) => "corrupt-chunk",
            SyncError::Store(_) => "store",
            SyncError::Assemble(_) => "assemble",
            SyncError::NotInList(_) | SyncError::Finished => "other",
        };
        EngineError {
            kind,
            message: e.message(),
        }
    }
}

/// The Synced indexes loaded in this Worker, by slot.
#[derive(Default)]
pub struct Engine {
    slots: HashMap<String, Arc<SyncState>>,
}

impl Engine {
    pub fn new() -> Engine {
        Engine::default()
    }

    fn state_for(&mut self, slot: &str, server_url: &str, database: &str) -> Arc<SyncState> {
        Arc::clone(
            self.slots.entry(slot.to_string()).or_insert_with(|| {
                Arc::new(SyncState::new(SyncedSource::new(server_url, database)))
            }),
        )
    }

    /// Starts a sync to the Chunk list `list_json` (what `readListReply`
    /// gave). The old Synced index of the slot stays searchable until the
    /// session finishes.
    #[allow(clippy::too_many_arguments)] // mirrors the JS call: each argument is one thing the page knows
    pub fn begin(
        &mut self,
        slot: &str,
        server_url: &str,
        database: &str,
        list_json: &str,
        etag: Option<String>,
        folded_names: bool,
        store: Box<dyn ChunkStore>,
    ) -> Result<Session, EngineError> {
        let list = parse_list(list_json).ok_or_else(EngineError::invalid)?;
        let folded: FoldedNames = folded_names.into();
        let plan = SyncPlan::new(list.clone(), &*store, folded)?;
        let state = self.state_for(slot, server_url, database);
        Ok(Session {
            plan,
            state,
            store,
            list,
            etag,
            folded,
            progress: SyncProgress::new(),
        })
    }

    /// Loads the Synced index a saved state describes from the Chunks in
    /// `store`, without the network. `{"status": "restored", last_synced,
    /// index_version, etag}`, `"evicted"` (Chunks of the state are missing: the
    /// browser removed them), or `"damaged"` (the state itself does not parse,
    /// is of a newer format, or its Chunks do not match it; nothing is loaded).
    pub fn restore(
        &mut self,
        slot: &str,
        server_url: &str,
        database: &str,
        state_json: &str,
        store: &mut dyn ChunkStore,
    ) -> Result<String, EngineError> {
        let Some(saved) = parse_state(state_json) else {
            return Ok(json!({"status": "damaged"}).to_string());
        };
        let mut plan = SyncPlan::new(saved.list.clone(), &*store, saved.folded)?;
        if !plan.missing().is_empty() {
            return Ok(json!({"status": "evicted"}).to_string());
        }
        let state = self.state_for(slot, server_url, database);
        match plan.finish(&state, store, saved.last_synced) {
            Ok(Finished::Swapped(report)) => Ok(json!({
                "status": "restored",
                "last_synced": saved.last_synced,
                "index_version": report.index_version,
                "etag": saved.etag,
            })
            .to_string()),
            Ok(_) => {
                // Chunks went missing or bad while assembling (the store
                // deleted the bad ones).
                self.slots.remove(slot);
                Ok(json!({"status": "damaged"}).to_string())
            }
            Err(e @ SyncError::Store(_)) => Err(e.into()),
            Err(_) => {
                self.slots.remove(slot);
                Ok(json!({"status": "damaged"}).to_string())
            }
        }
    }

    /// Drops the Synced index of one slot from memory.
    pub fn forget(&mut self, slot: &str) {
        self.slots.remove(slot);
    }

    /// Drops every slot starting with `prefix` (all of one User's: a slot is
    /// the JSON array `[server, user, database]`, so the prefix is the text of
    /// `[server, user` followed by a comma).
    pub fn forget_prefix(&mut self, prefix: &str) {
        self.slots.retain(|slot, _| !slot.starts_with(prefix));
    }

    /// Whether a slot has a Synced index in memory.
    pub fn is_loaded(&self, slot: &str) -> bool {
        self.slots.get(slot).is_some_and(|s| s.current().is_some())
    }

    /// Searches the Synced index of `slot`: `{"hits": [...], "capped": bool}`
    /// with the Hits in the Server's JSON shape, in `order_json` order, at most
    /// `limit`; `capped` when more matched. A slot without a Synced index is
    /// `no-index`.
    pub fn search(
        &self,
        slot: &str,
        query: &str,
        order_json: &str,
        now: i64,
        zone: Option<&str>,
        limit: usize,
    ) -> Result<String, EngineError> {
        let synced = self
            .slots
            .get(slot)
            .and_then(|s| s.current())
            .ok_or(EngineError {
                kind: "no-index",
                message: Message::plain("sync-error-source"),
            })?;
        let query = Query::parse(query).map_err(|_| EngineError::invalid())?;
        let order: Order = serde_json::from_str(order_json).map_err(|_| EngineError::invalid())?;
        let ctx = SearchContext {
            now,
            zone: zone
                .and_then(QueryZone::from_name)
                .unwrap_or(QueryZone::UTC),
        };
        let databases = Databases::new().with_synced_index(&synced);
        // One more than asked, to tell "exactly the limit" from "more".
        let options = SearchOptions::new()
            .order(order)
            .limit(limit.saturating_add(1));
        let found = databases
            .search(&query, &ctx, &options)
            .map_err(|_| EngineError::invalid())?;
        let capped = found.hits.len() > limit;
        let hits: Vec<Value> = found
            .hits
            .iter()
            .take(limit)
            .map(|h| serde_json::to_value(h.json_view()).unwrap_or(Value::Null))
            .collect();
        Ok(json!({"hits": hits, "capped": capped}).to_string())
    }
}

/// The most Hits a local search returns (the model's limit).
pub const SEARCH_LIMIT: usize = LOCAL_HIT_LIMIT;

fn parse_list(json: &str) -> Option<ChunkList> {
    ChunkList::from_json(&serde_json::from_str::<Value>(json).ok()?)
}

struct Saved {
    list: ChunkList,
    etag: Option<String>,
    last_synced: u64,
    folded: FoldedNames,
}

fn parse_state(json: &str) -> Option<Saved> {
    let v: Value = serde_json::from_str(json).ok()?;
    if v.get("format")?.as_u64()? != STATE_FORMAT {
        return None;
    }
    Some(Saved {
        list: ChunkList::from_json(v.get("chunk_list")?)?,
        etag: match v.get("etag")? {
            Value::Null => None,
            other => Some(other.as_str()?.to_string()),
        },
        last_synced: v.get("last_synced")?.as_u64()?,
        folded: v.get("folded_names")?.as_bool()?.into(),
    })
}

fn state_json(
    list: &ChunkList,
    etag: &Option<String>,
    last_synced: u64,
    folded: FoldedNames,
) -> String {
    json!({
        "format": STATE_FORMAT,
        "etag": etag,
        "last_synced": last_synced,
        "folded_names": folded == FoldedNames::Include,
        "chunk_list": list.to_json(),
    })
    .to_string()
}

/// The Chunks a Chunk list needs (with the folded-name Chunks when `folded`),
/// as hex.
fn live_of(list: &ChunkList, folded: FoldedNames) -> Vec<String> {
    let folded = match (folded, list.folded()) {
        (FoldedNames::Include, Some(refs)) => refs,
        _ => &[],
    };
    let live: BTreeSet<String> = list
        .main()
        .iter()
        .chain(folded)
        .map(|c| c.hash.to_hex())
        .collect();
    live.into_iter().collect()
}

/// A saved state with a new `last_synced` and everything else as it was (the
/// 64-bit `index_version` of its Chunk list, and fields this build does not
/// know, included). `None` when it does not parse.
pub fn refreshed_state(saved_json: &str, last_synced: u64) -> Option<String> {
    parse_state(saved_json)?;
    let mut v: Value = serde_json::from_str(saved_json).ok()?;
    v.as_object_mut()?
        .insert("last_synced".into(), json!(last_synced));
    Some(v.to_string())
}

/// The Chunks a saved state needs, as hex, for garbage collection. `None`
/// when the state does not parse.
pub fn live_hashes_of_state(state_json: &str) -> Option<Vec<String>> {
    let saved = parse_state(state_json)?;
    Some(live_of(&saved.list, saved.folded))
}

/// Removes the Chunks of `store` that are not among `live` (hex) and have
/// been idle for `grace_secs`; how many went.
pub fn collect_garbage_hex(store: &mut dyn ChunkStore, live: &[String], grace_secs: u64) -> usize {
    collect_garbage(
        store,
        live.iter().filter_map(|h| ChunkHash::from_hex(h)),
        Duration::from_secs(grace_secs),
    )
}

/// One sync, step by step (see `SyncPlan`).
pub struct Session {
    plan: SyncPlan,
    state: Arc<SyncState>,
    store: Box<dyn ChunkStore>,
    list: ChunkList,
    etag: Option<String>,
    folded: FoldedNames,
    progress: SyncProgress,
}

impl Session {
    /// `{needed_chunks, needed_bytes, reused_chunks, reused_bytes, percent}`
    /// (`percent`: how much of the sync is done, 0 to 100).
    pub fn planned(&mut self) -> String {
        let planned = self.plan.planned();
        let percent = self.progress.on(&planned);
        match planned {
            SyncEvent::Planned {
                needed_chunks,
                needed_bytes,
                reused_chunks,
                reused_bytes,
            } => json!({
                "needed_chunks": needed_chunks,
                "needed_bytes": needed_bytes,
                "reused_chunks": reused_chunks,
                "reused_bytes": reused_bytes,
                "percent": percent,
            })
            .to_string(),
            _ => "{}".into(),
        }
    }

    /// Every Chunk this sync's Synced index is made of (hex): what assembling
    /// reads, so the store must be able to read them all.
    pub fn live(&self) -> Vec<String> {
        live_of(&self.list, self.folded)
    }

    /// The hashes (hex) still to fetch.
    pub fn missing(&self) -> Vec<String> {
        self.plan.missing().iter().map(ChunkHash::to_hex).collect()
    }

    /// Hands over a fetched Chunk: `{"result": "stored", "bytes", "percent"}`
    /// (`percent`: the new progress when it changed, else null), `"rejected"`
    /// (does not match its hash: fetch it again) or `"already"`.
    pub fn accept(&mut self, hex: &str, bytes: &[u8]) -> Result<String, EngineError> {
        let hash = ChunkHash::from_hex(hex).ok_or_else(EngineError::invalid)?;
        let answer = self.plan.accept(&hash, bytes.to_vec(), &mut *self.store)?;
        Ok(match answer {
            Accepted::Stored { bytes } => json!({
                "result": "stored",
                "bytes": bytes,
                "percent": self.progress.on(&SyncEvent::Fetched { bytes }),
            }),
            Accepted::Rejected => json!({"result": "rejected"}),
            Accepted::AlreadyHad => json!({"result": "already"}),
        }
        .to_string())
    }

    /// Assembles and swaps: `{"result": "swapped", report, state}` (`state`
    /// is the JSON to persist), `{"result": "incomplete", hashes}` or
    /// `{"result": "repair", hashes, bytes}` (fetch these, `accept`, finish again).
    pub fn finish(&mut self, now: u64) -> Result<String, EngineError> {
        let answer = self.plan.finish(&self.state, &mut *self.store, now)?;
        let hex = |hashes: &[ChunkHash]| hashes.iter().map(ChunkHash::to_hex).collect::<Vec<_>>();
        Ok(match answer {
            Finished::Swapped(report) => json!({
                "result": "swapped",
                "report": {
                    "index_version": report.index_version,
                    "fetched_chunks": report.fetched_chunks,
                    "fetched_bytes": report.fetched_bytes,
                    "reused_chunks": report.reused_chunks,
                    "reused_bytes": report.reused_bytes,
                },
                "state": state_json(&self.list, &self.etag, now, self.folded),
            }),
            Finished::Incomplete(hashes) => json!({"result": "incomplete", "hashes": hex(&hashes)}),
            Finished::Repair { hashes, bytes } => {
                let percent = self.progress.on(&SyncEvent::Repairing {
                    chunks: hashes.len(),
                    bytes,
                });
                json!({"result": "repair", "hashes": hex(&hashes), "bytes": bytes, "percent": percent})
            }
        }
        .to_string())
    }
}

/// Maps the answer to the Chunk list request (see `read_list_reply`):
/// `{"result": "fresh", list, etag}` (`list` is the JSON text to hand to
/// `begin`), `{"result": "not-modified"}`, or `{"result": "error", kind}`.
pub fn read_list_reply_json(status: u16, etag: Option<String>, body: &[u8]) -> String {
    match read_list_reply(HttpReply {
        status,
        etag,
        body: body.to_vec(),
    }) {
        Ok(ListReply::Fresh { list, etag }) => {
            json!({"result": "fresh", "list": list.to_json().to_string(), "etag": etag})
        }
        Ok(ListReply::NotModified) => json!({"result": "not-modified"}),
        Err(e) => json!({"result": "error", "kind": fetch_kind(&e)}),
    }
    .to_string()
}

/// What a Chunk request's status means: `ok`, `version-gone` or `network`.
pub fn read_chunk_reply_kind(status: u16) -> &'static str {
    match locate64_core::read_chunk_reply(HttpReply {
        status,
        etag: None,
        body: Vec::new(),
    }) {
        Ok(_) => "ok",
        Err(e) => fetch_kind(&e),
    }
}
