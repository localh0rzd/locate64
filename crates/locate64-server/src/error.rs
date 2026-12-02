//! The shared JSON error shape: `{code, message_id, args, status}`; Query
//! errors add a top-level `position`.
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    args: Value,
    position: Option<usize>,
    retry_after: Option<u64>,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str) -> ApiError {
        ApiError {
            status,
            code,
            args: json!({}),
            position: None,
            retry_after: None,
        }
    }

    pub fn with_args(mut self, args: Value) -> ApiError {
        self.args = args;
        self
    }

    /// Adds a `Retry-After` header (seconds).
    pub fn with_retry_after(mut self, seconds: u64) -> ApiError {
        self.retry_after = Some(seconds);
        self
    }

    pub fn at_position(mut self, position: usize) -> ApiError {
        self.position = Some(position);
        self
    }

    /// The machine-readable error code.
    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn unauthenticated() -> ApiError {
        ApiError::new(StatusCode::UNAUTHORIZED, "unauthenticated")
    }

    pub fn invalid_request() -> ApiError {
        ApiError::new(StatusCode::BAD_REQUEST, "invalid_request")
    }

    pub fn unknown_database(name: &str) -> ApiError {
        ApiError::new(StatusCode::BAD_REQUEST, "unknown_database")
            .with_args(json!({"database": name}))
    }

    /// A body whose fields were rejected: `args.errors` lists each field
    /// with the problem found.
    pub fn invalid_fields(
        code: &'static str,
        errors: Vec<crate::definitions::FieldError>,
    ) -> ApiError {
        let errors: Vec<Value> = errors
            .into_iter()
            .map(|e| json!({"field": e.field, "problem": e.problem}))
            .collect();
        ApiError::new(StatusCode::BAD_REQUEST, code).with_args(json!({"errors": errors}))
    }

    pub fn result_expired() -> ApiError {
        ApiError::new(StatusCode::GONE, "result_expired")
    }

    /// The Chunk list the client works from is no longer retained: it
    /// should ask for the current one.
    pub fn version_gone() -> ApiError {
        ApiError::new(StatusCode::GONE, "version_gone")
    }

    /// The User already has the allowed number of searches running.
    pub fn too_many_searches(limit: usize) -> ApiError {
        ApiError::new(StatusCode::TOO_MANY_REQUESTS, "too_many_searches")
            .with_args(json!({"limit": limit}))
            .with_retry_after(1)
    }

    /// The User already holds the allowed number of event streams.
    pub fn too_many_streams(limit: usize) -> ApiError {
        ApiError::new(StatusCode::TOO_MANY_REQUESTS, "too_many_streams")
            .with_args(json!({"limit": limit}))
            .with_retry_after(1)
    }

    /// A Guest limit is used up: `limit` names it (`searches`, `streams` or
    /// `content_bytes`) and `retry_after` is whole seconds, at least 1.
    pub fn rate_limited(limit: &str, retry_after: u64) -> ApiError {
        let retry_after = retry_after.max(1);
        ApiError::new(StatusCode::TOO_MANY_REQUESTS, "rate_limited")
            .with_args(json!({"limit": limit, "retry_after": retry_after}))
            .with_retry_after(retry_after)
    }

    pub fn not_found() -> ApiError {
        ApiError::new(StatusCode::NOT_FOUND, "not_found")
    }

    /// The User may see the Entry but lacks the `content` Permission.
    pub fn no_content_permission() -> ApiError {
        ApiError::new(StatusCode::FORBIDDEN, "no_content_permission")
    }

    /// Whether this is the refusal of [`ApiError::no_content_permission`].
    pub fn is_no_content_permission(&self) -> bool {
        self.code() == "no_content_permission"
    }

    /// The Entry is a folder or a symlink: it has no bytes to serve.
    pub fn not_downloadable(kind: locate64_core::EntryKind) -> ApiError {
        ApiError::new(StatusCode::CONFLICT, "not_downloadable")
            .with_args(json!({"kind": serde_json::to_value(kind).unwrap_or(Value::Null)}))
    }

    /// An Entry of the Index whose file is no longer on disk (the Index is
    /// stale until the next Update).
    pub fn file_missing() -> ApiError {
        ApiError::new(StatusCode::NOT_FOUND, "file_missing")
    }

    /// Content cannot be served safely on this platform.
    pub fn content_unsupported() -> ApiError {
        ApiError::new(StatusCode::NOT_IMPLEMENTED, "content_unsupported")
    }

    pub fn method_not_allowed() -> ApiError {
        ApiError::new(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed")
    }

    pub fn internal() -> ApiError {
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal")
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({
            "code": self.code,
            "message_id": format!("error-{}", self.code.replace('_', "-")),
            "args": self.args,
            "status": self.status.as_u16(),
        });
        if let Some(p) = self.position {
            body["position"] = json!(p);
        }
        let mut response = (self.status, Json(body)).into_response();
        if let Some(seconds) = self.retry_after {
            response
                .headers_mut()
                .insert(axum::http::header::RETRY_AFTER, seconds.into());
        }
        response
    }
}
