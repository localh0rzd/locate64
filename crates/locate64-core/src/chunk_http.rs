//! The HTTP side of a sync: which URLs to ask and what the answers mean.
//!
//! The mapping is pure ([`read_list_reply`], [`read_chunk_reply`]), so a
//! `fetch` based client (the wasm build) reuses it and only supplies its own
//! transport. [`HttpExport`] puts the mapping behind a blocking [`HttpGet`]
//! for native clients and implements the sync engine's [`ChunkListSource`]
//! and [`ChunkFetcher`].

use crate::chunk_sync::{ChunkFetcher, ChunkListSource, FetchError};
use crate::export::{ChunkHash, ChunkList};
use std::sync::{Arc, Mutex};

/// What a GET answered: the status, its `ETag` header and the body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpReply {
    pub status: u16,
    pub etag: Option<String>,
    pub body: Vec<u8>,
}

/// The conditional headers of a GET.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Conditions<'a> {
    /// Sent as `If-None-Match`: the `ETag` of the list the client holds.
    pub if_none_match: Option<&'a str>,
    /// Sent as `Locate64-Chunk-List`: the `ETag` of the Chunk list a Chunk is
    /// fetched for, so that the Server can tell a client that its version is
    /// gone. A custom header, not `If-Match`: that one is a precondition
    /// (a browser's Fetch makes such a request uncacheable, and a Server may
    /// not answer 200 to a false one), and a Chunk must stay cacheable.
    pub chunk_list: Option<&'a str>,
}

/// An authenticated GET against a Server, relative to its base URL. Called
/// from several threads at once.
pub trait HttpGet: Sync {
    /// `path` starts with `/api/v1`; `conditions` are sent as headers. An
    /// `Err` is a failure to get any answer.
    fn get(&self, path: &str, conditions: Conditions<'_>) -> Result<HttpReply, String>;
}

/// Where the Chunk list of `database` is.
pub fn export_path(database: &str) -> String {
    format!("/api/v1/databases/{database}/export")
}

/// Where the Chunk named `hash` is.
pub fn chunk_path(hash: &ChunkHash) -> String {
    format!("/api/v1/chunks/{hash}")
}

/// What the Server said about the Chunk list.
#[derive(Debug, PartialEq)]
pub enum ListReply {
    /// A new list, with the `ETag` to revalidate it by.
    Fresh {
        list: ChunkList,
        etag: Option<String>,
    },
    /// The list the client holds is still current.
    NotModified,
}

/// Maps the answer to the Chunk list request: 403 and 404 mean the User no
/// longer has this Export, any other failure is the network's.
pub fn read_list_reply(reply: HttpReply) -> Result<ListReply, FetchError> {
    match reply.status {
        200 => {
            let list = serde_json::from_slice::<serde_json::Value>(&reply.body)
                .ok()
                .and_then(|v| ChunkList::from_json(&v))
                .ok_or_else(|| FetchError::Network("the Chunk list is malformed".into()))?;
            Ok(ListReply::Fresh {
                list,
                etag: reply.etag,
            })
        }
        304 => Ok(ListReply::NotModified),
        403 | 404 => Err(FetchError::AccessWithdrawn),
        status => Err(FetchError::Network(format!("HTTP {status}"))),
    }
}

/// Maps the answer to a Chunk request: a 410 `version_gone` says the Chunk
/// list the client works from is no longer kept. A 404 means the same or
/// that the Rule set changed (the Server answers 404 for a Chunk its
/// caller's current Rule set cannot see), and a 403 is treated alike: only
/// the Chunk list request decides whether access ended.
pub fn read_chunk_reply(reply: HttpReply) -> Result<Vec<u8>, FetchError> {
    match reply.status {
        200 => Ok(reply.body),
        403 | 404 | 410 => Err(FetchError::VersionGone),
        status => Err(FetchError::Network(format!("HTTP {status}"))),
    }
}

/// A Server's Export of one Database, over a blocking transport. Keeps the
/// last Chunk list with its `ETag`, so asking again costs a 304.
pub struct HttpExport<T> {
    transport: T,
    database: String,
    held: Mutex<Option<(String, Arc<ChunkList>)>>,
}

impl<T: HttpGet> HttpExport<T> {
    pub fn new(transport: T, database: &str) -> HttpExport<T> {
        HttpExport {
            transport,
            database: database.to_string(),
            held: Mutex::new(None),
        }
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Option<(String, Arc<ChunkList>)>> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl<T: HttpGet> ChunkListSource for HttpExport<T> {
    fn chunk_list(&self) -> Result<ChunkList, FetchError> {
        let held = self.held().clone();
        let reply = self
            .transport
            .get(
                &export_path(&self.database),
                Conditions {
                    if_none_match: held.as_ref().map(|(etag, _)| etag.as_str()),
                    chunk_list: None,
                },
            )
            .map_err(FetchError::Network)?;
        match read_list_reply(reply) {
            Ok(ListReply::Fresh { list, etag }) => {
                let list = Arc::new(list);
                let out = ChunkList::clone(&list);
                *self.held() = etag.map(|etag| (etag, list));
                Ok(out)
            }
            Ok(ListReply::NotModified) => {
                held.map(|(_, list)| ChunkList::clone(&list))
                    .ok_or_else(|| {
                        FetchError::Network("304 without a Chunk list to revalidate".into())
                    })
            }
            Err(e) => {
                if e == FetchError::AccessWithdrawn {
                    *self.held() = None;
                }
                Err(e)
            }
        }
    }
}

impl<T: HttpGet> ChunkFetcher for HttpExport<T> {
    fn fetch(&self, hash: &ChunkHash) -> Result<Vec<u8>, FetchError> {
        let held = self.held().as_ref().map(|(etag, _)| etag.clone());
        let reply = self
            .transport
            .get(
                &chunk_path(hash),
                Conditions {
                    if_none_match: None,
                    chunk_list: held.as_deref(),
                },
            )
            .map_err(FetchError::Network)?;
        let result = read_chunk_reply(reply);
        if result == Err(FetchError::VersionGone) {
            // the list moved on: the next one must not be revalidated
            *self.held() = None;
        }
        result
    }
}
