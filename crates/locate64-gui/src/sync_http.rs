//! The native transport of a sync: `HttpGet` over the GUI's [`Transport`].
//! What the answers mean is `locate64_core::HttpExport`'s business.

use crate::server::{Method, Request, Transport};
use locate64_core::{Conditions, HttpGet, HttpReply};
use std::sync::Arc;
use std::time::Duration;

/// How long one request, a Chunk of a few hundred KiB included, may take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
/// The largest Chunk list read (a large Export's is a few MiB).
const MAX_LIST_BODY: u64 = 64 << 20;
/// The largest Chunk read: a stored Chunk is at most about 256 KiB compressed.
const MAX_CHUNK_BODY: u64 = 1 << 20;

/// GETs from one Server with one API token.
pub struct TransportGet {
    transport: Arc<dyn Transport>,
    base: String,
    token: String,
}

impl TransportGet {
    /// `base` is the Server's URL (with its base path, if any).
    pub fn new(transport: Arc<dyn Transport>, base: &str, token: &str) -> TransportGet {
        TransportGet {
            transport,
            base: base.trim_end_matches('/').to_string(),
            token: token.to_string(),
        }
    }
}

impl HttpGet for TransportGet {
    fn get(&self, path: &str, conditions: Conditions<'_>) -> Result<HttpReply, String> {
        let limit = if path.starts_with("/api/v1/chunks/") {
            MAX_CHUNK_BODY
        } else {
            MAX_LIST_BODY
        };
        let mut request =
            Request::new(Method::Get, format!("{}{path}", self.base), REQUEST_TIMEOUT)
                .bearer(&self.token)
                .max_body(limit);
        if let Some(etag) = conditions.if_none_match {
            request = request.header("If-None-Match", etag);
        }
        if let Some(etag) = conditions.chunk_list {
            request = request.header("Locate64-Chunk-List", etag);
        }
        let reply = self.transport.send_bytes(&request)?;
        Ok(HttpReply {
            status: reply.status,
            etag: reply.etag,
            body: reply.body,
        })
    }
}
