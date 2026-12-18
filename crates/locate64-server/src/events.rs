//! The event bus and the SSE endpoint `GET /api/v1/events`.
//!
//! # The stream
//!
//! `text/event-stream`. Each event has an `id`, an `event` name and a JSON
//! `data` object naming the `database`:
//!
//! - `update_started` (`trigger`), `update_progress` (`phase`: `scanning`,
//!   `building` or `writing`; sent when the phase changes), then
//!   `update_finished` (`duration_ms`), `update_failed` or `update_cancelled`
//!   (an Admin stopped it; the previous Index stays), in that order for one
//!   Update. An Update stopped while queued sends only `update_cancelled`;
//! - `update_detail`: the running Update's full snapshot (`phase`, `files`,
//!   `folders`, `bytes`, `errors`, `recent_dir`, `started` in Unix seconds,
//!   `previous_entries` or null), at most about four a second. Sent only to
//!   subscribers whose Rule set for the Database is unrestricted (in
//!   practice the Admin), because counts and paths could leak what lies
//!   outside a restricted view. It has no `id` and is not kept for
//!   `Last-Event-ID` replay: only the newest one per Database is held, and a
//!   new stream starts with the next one. A stream sends it right after the
//!   event that was newest when it was published (or first, if the stream is
//!   past that event), so for one Update it comes after `update_started` and
//!   before `update_finished`/`update_failed`/`update_cancelled`;
//! - `index_updated` (`index_version`), after `update_finished`, the last
//!   event of a successful Update. All events of an Update are published
//!   while the Database is still reserved, so those of two Updates of one
//!   Database never interleave;
//! - `config_changed` (`part`: `databases`, `users`, `access`, `web_links`,
//!   `settings`, `saved_searches` or `tunnel`; `database` when the change concerns
//!   one), after any change to the Server's definitions, whoever made it.
//!   The client refetches only that part. Who gets it depends on the part:
//!   `databases` goes to those who can see the Database (for a deleted one,
//!   those who could when it was deleted); `users` and `settings` to Admins;
//!   `access` to Admins and to the User (or Guest) whose rules changed, who
//!   also gets `databases` since what they see changed; `web_links` to
//!   everyone, or to the owner of an own list; `saved_searches` only to the
//!   User whose account Saved searches changed; `tunnel` (the Tunnel's
//!   state changed) to Admins;
//! - `resync`, with no Database: events were missed and cannot be replayed,
//!   so the client reloads its state (Database list, results).
//!
//! Only events of Databases the subscriber can see are sent, judged by their
//! Rule set at the moment of sending. No event carries counts or paths, so a
//! restricted User learns nothing about what lies outside their view
//! (`update_detail` is the exception, and only unrestricted subscribers get it).
//!
//! Event ids look like `<boot>-<seq>`: `boot` is random per Server run and
//! `seq` counts events from 1. The bus keeps the last events
//! (`replay_buffer`). A client that reconnects with `Last-Event-ID` gets what
//! it missed; when the id is from another run (or unreadable), or the gap is
//! larger than the buffer, it gets one `resync` event carrying the newest id,
//! and the stream goes on from there. Without `Last-Event-ID` the stream
//! starts at the newest event.
//!
//! A stream that starts without `Last-Event-ID`, or gets `resync`, is first
//! told what is already running, since the events that announced it are
//! past: for each Database it can see whose Update is running, one
//! `update_progress` with the current phase, and for an unrestricted
//! subscriber the held `update_detail` after it. Neither has an `id`. A held
//! `update_detail` is dropped when the next Update of its Database starts.
//!
//! A comment line (`: keepalive`) is sent whenever the stream has been silent
//! for the keepalive interval, counted on the Server's clock. A User may hold
//! `max_streams_per_user` streams; more get 429 `too_many_streams`.
use crate::api::{AppState, Shared};
use crate::auth::Viewer;
use crate::error::ApiError;
use crate::stream::{CancelOnDrop, GuestEnd, LineStream};
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::Response;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

/// How the Server pushes events.
#[derive(Clone, Debug)]
pub struct EventSettings {
    /// A stream silent for this long gets a keepalive comment (whole
    /// seconds of the Server's clock; at least one).
    pub keepalive: Duration,
    /// Events kept for `Last-Event-ID` replay (at least 1).
    pub replay_buffer: usize,
    /// Streams one User may hold at once (at least 1); further ones are
    /// refused with 429 `too_many_streams`.
    pub max_streams_per_user: usize,
}

impl Default for EventSettings {
    fn default() -> Self {
        EventSettings {
            keepalive: Duration::from_secs(15),
            replay_buffer: 256,
            max_streams_per_user: 8,
        }
    }
}

/// What an event tells.
#[derive(Clone, Copy, Debug)]
pub enum EventKind {
    UpdateStarted,
    UpdateProgress,
    UpdateFinished,
    IndexUpdated,
    UpdateFailed,
    UpdateCancelled,
    ConfigChanged,
    Resync,
}

/// A part of the Server's state that a `config_changed` event names.
#[derive(Clone, Copy, Debug)]
pub enum ConfigPart {
    Databases,
    Users,
    Access,
    WebLinks,
    Settings,
    SavedSearches,
    Tunnel,
}

impl ConfigPart {
    fn name(self) -> &'static str {
        match self {
            ConfigPart::Databases => "databases",
            ConfigPart::Users => "users",
            ConfigPart::Access => "access",
            ConfigPart::WebLinks => "web_links",
            ConfigPart::Settings => "settings",
            ConfigPart::SavedSearches => "saved_searches",
            ConfigPart::Tunnel => "tunnel",
        }
    }
}

/// Who an event goes to.
#[derive(Clone, Debug)]
pub enum Audience {
    Everyone,
    /// Those who can see the Database, judged at the moment of sending.
    Database(String),
    /// Exactly these owners (User names, or the Guest's id).
    Owners(HashSet<String>),
    Admins,
    /// Admins, and this owner.
    AdminsAnd(String),
}

impl EventKind {
    /// The SSE `event:` name.
    fn name(self) -> &'static str {
        match self {
            EventKind::UpdateStarted => "update_started",
            EventKind::UpdateProgress => "update_progress",
            EventKind::UpdateFinished => "update_finished",
            EventKind::IndexUpdated => "index_updated",
            EventKind::UpdateFailed => "update_failed",
            EventKind::UpdateCancelled => "update_cancelled",
            EventKind::ConfigChanged => "config_changed",
            EventKind::Resync => "resync",
        }
    }
}

#[derive(Clone)]
struct Event {
    seq: u64,
    kind: EventKind,
    audience: Audience,
    data: Value,
}

#[derive(Clone)]
struct Detail {
    generation: u64,
    anchor: u64,
    database: String,
    data: Value,
}

struct Buffer {
    next_seq: u64,
    events: VecDeque<Event>,
    /// The newest `update_detail` per Database (so at most one entry per
    /// Database), with a counter that grows with each and the seq of the
    /// newest event when it was published (its anchor); outside `events`, so
    /// it is never replayed.
    details: HashMap<String, Detail>,
    detail_gen: u64,
}

pub struct EventBus {
    /// Random per run, so ids of another run are recognised.
    boot: String,
    buffer: Mutex<Buffer>,
    capacity: usize,
    keepalive_secs: u64,
    pub(crate) max_streams: usize,
    latest: watch::Sender<u64>,
}

impl EventBus {
    pub fn new(settings: &EventSettings) -> EventBus {
        EventBus {
            boot: crate::auth::random_token()[..8].to_string(),
            buffer: Mutex::new(Buffer {
                next_seq: 1,
                events: VecDeque::new(),
                details: HashMap::new(),
                detail_gen: 0,
            }),
            capacity: settings.replay_buffer.max(1),
            keepalive_secs: settings.keepalive.as_secs().max(1),
            max_streams: settings.max_streams_per_user.max(1),
            latest: watch::channel(0).0,
        }
    }

    /// Records an event about `database`.
    pub fn publish(&self, kind: EventKind, database: &str, mut data: Value) {
        // the snapshot held from the Database's previous Update says nothing
        // about this one: a stream opened now must not show it as running
        if matches!(kind, EventKind::UpdateStarted) {
            self.buffer.lock().unwrap().details.remove(database);
        }
        data["database"] = json!(database);
        self.push(kind, Audience::Database(database.to_string()), data);
    }

    /// Records that `part` of the Server's state changed, for `audience`.
    pub fn publish_config(&self, part: ConfigPart, database: Option<&str>, audience: Audience) {
        let mut data = json!({"part": part.name()});
        if let Some(database) = database {
            data["database"] = json!(database);
        }
        self.push(EventKind::ConfigChanged, audience, data);
    }

    /// Puts an event in the replay buffer and wakes the subscribers.
    fn push(&self, kind: EventKind, audience: Audience, data: Value) {
        let mut buffer = self.buffer.lock().unwrap();
        let seq = buffer.next_seq;
        buffer.next_seq += 1;
        buffer.events.push_back(Event {
            seq,
            kind,
            audience,
            data,
        });
        while buffer.events.len() > self.capacity {
            buffer.events.pop_front();
        }
        self.latest.send_replace(seq);
    }

    /// Offers the running Update's snapshot to the subscribers entitled to
    /// it. Only the newest is kept (a slow subscriber skips ahead), and not
    /// in the replay buffer.
    pub fn publish_detail(&self, database: &str, mut data: Value) {
        data["database"] = json!(database);
        let mut buffer = self.buffer.lock().unwrap();
        buffer.detail_gen += 1;
        let generation = buffer.detail_gen;
        let anchor = buffer.next_seq - 1;
        buffer.details.insert(
            database.to_string(),
            Detail {
                generation,
                anchor,
                database: database.to_string(),
                data,
            },
        );
        let newest = buffer.next_seq - 1;
        drop(buffer);
        self.latest.send_replace(newest);
    }

    /// The newest snapshot of `database`'s current or last Update, without
    /// its name. Whether that Update still runs is the caller's to check.
    pub(crate) fn held_detail(&self, database: &str) -> Option<Value> {
        let buffer = self.buffer.lock().unwrap();
        let mut data = buffer.details.get(database)?.data.clone();
        if let Some(o) = data.as_object_mut() {
            o.remove("database");
        }
        Some(data)
    }

    /// The snapshot held for each Database whose current or last Update
    /// published one.
    fn held_details(&self) -> HashMap<String, Value> {
        let buffer = self.buffer.lock().unwrap();
        buffer
            .details
            .iter()
            .map(|(db, d)| (db.clone(), d.data.clone()))
            .collect()
    }

    /// The counter of the newest detail published so far.
    fn detail_generation(&self) -> u64 {
        self.buffer.lock().unwrap().detail_gen
    }

    /// What a subscriber at `cursor` is owed, read under one lock so the two
    /// are consistent: the events after the cursor (`None` when they cannot
    /// all be given) and the held details newer than `seen`, oldest first.
    fn snapshot(&self, cursor: Option<u64>, seen: u64) -> (Option<Vec<Event>>, Vec<Detail>) {
        let buffer = self.buffer.lock().unwrap();
        let events = cursor.and_then(|c| Self::events_after(&buffer, c));
        let mut details: Vec<Detail> = buffer
            .details
            .values()
            .filter(|d| d.generation > seen)
            .cloned()
            .collect();
        details.sort_by_key(|d| d.generation);
        (events, details)
    }

    fn newest(&self) -> u64 {
        self.buffer.lock().unwrap().next_seq - 1
    }

    fn id(&self, seq: u64) -> String {
        format!("{}-{seq}", self.boot)
    }

    /// The cursor a `Last-Event-ID` stands for; `None` when it is from
    /// another run or unreadable.
    fn parse_id(&self, id: &str) -> Option<u64> {
        let (boot, seq) = id.trim().split_once('-')?;
        (boot == self.boot).then(|| seq.parse().ok()).flatten()
    }

    /// The events after `cursor`, or `None` when they cannot all be given:
    /// the cursor is older than the buffer or from the future.
    fn events_after(buffer: &Buffer, cursor: u64) -> Option<Vec<Event>> {
        let newest = buffer.next_seq - 1;
        if cursor > newest {
            return None;
        }
        if cursor == newest {
            return Some(Vec::new());
        }
        match buffer.events.front() {
            Some(oldest) if oldest.seq <= cursor + 1 => Some(
                buffer
                    .events
                    .iter()
                    .filter(|e| e.seq > cursor)
                    .cloned()
                    .collect(),
            ),
            _ => None,
        }
    }

    /// An event without an id: it does not move the client's replay cursor.
    fn render_detail(data: &Value) -> Bytes {
        Bytes::from(format!("event: update_detail\ndata: {data}\n\n"))
    }

    fn render(&self, e: &Event) -> Bytes {
        Bytes::from(format!(
            "id: {}\nevent: {}\ndata: {}\n\n",
            self.id(e.seq),
            e.kind.name(),
            e.data
        ))
    }
}

pub(crate) async fn events(
    axum::extract::State(app): Shared,
    user: Viewer,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let permit = app
        .event_streams
        .acquire(&user.pool_key(), app.events.max_streams)
        .ok_or_else(|| ApiError::too_many_streams(app.events.max_streams))?;
    // a header that is there but not ours means the client must resync
    let last_id = headers
        .get("last-event-id")
        .map(|v| v.to_str().ok().and_then(|v| app.events.parse_id(v)));
    let (tx, rx) = mpsc::channel(16);
    crate::task::spawn(pump(app, user, last_id, tx, permit));
    let mut response = Response::new(Body::from_stream(LineStream {
        rx,
        _cancel: CancelOnDrop::new(),
        _held: None,
    }));
    let h = response.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-cache"),
    );
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    Ok(response)
}

/// Queues `line` for the client; false when the client is gone or the
/// Server is shutting down (a client that does not read cannot hold a
/// shutdown up).
/// A Guest's stream also ends at once when guest access is turned off
/// (`end` fires; a User's never does).
async fn send(
    tx: &mpsc::Sender<Bytes>,
    shutdown: &mut watch::Receiver<bool>,
    end: &mut GuestEnd,
    line: Bytes,
) -> bool {
    tokio::select! {
        biased;
        () = end.fired() => false,
        sent = tx.send(line) => sent.is_ok(),
        _ = shutdown.wait_for(|stopping| *stopping) => false,
    }
}

/// What a subscriber that knows nothing yet (a new stream, or one told to
/// resync) needs to show the Updates already running: for each one it can
/// see, `update_progress` with the current phase, and for an unrestricted
/// subscriber the held `update_detail` too. Neither has an id, so the replay
/// cursor does not move. Without this, a client that connects during a long
/// scan learns of it only at the next phase change.
fn running_state(app: &AppState, owner: &str) -> Vec<Bytes> {
    let running = app.updates.running();
    if running.is_empty() {
        return Vec::new();
    }
    let Ok(visible) = app.visibility_of(owner, &running) else {
        return Vec::new();
    };
    let held = app.events.held_details();
    let mut names: Vec<&String> = visible.keys().collect();
    names.sort();
    let mut out = Vec::new();
    for name in names {
        let detail = held.get(name);
        let phase = detail
            .and_then(|d| d["phase"].as_str())
            .unwrap_or("scanning");
        out.push(Bytes::from(format!(
            "event: update_progress\ndata: {}\n\n",
            json!({"database": name, "phase": phase})
        )));
        if let Some(detail) = detail
            && visible[name] == crate::access::Visibility::Full
        {
            out.push(EventBus::render_detail(detail));
        }
    }
    out
}

/// Feeds one subscriber until it disconnects or the Server shuts down.
/// `last_id` is `None` for a new stream, `Some(None)` for an id that cannot
/// be replayed.
async fn pump(
    app: Arc<AppState>,
    user: Viewer,
    last_id: Option<Option<u64>>,
    tx: mpsc::Sender<Bytes>,
    _permit: Arc<crate::stream::SlotPermit>,
) {
    let bus = &app.events;
    let owner = user.owner().to_string();
    let mut changed = bus.latest.subscribe();
    let mut shutdown = app.shutdown_signal();
    let mut guest_end = app.guest_end_of(&user);
    let mut cursor = match last_id {
        None => Some(bus.newest()),
        Some(id) => id,
    };
    let mut last_sent = app.clock.now();
    let mut detail_seen = bus.detail_generation();
    // A new stream starts at the newest event: what is running already
    // comes first. A replay (`Last-Event-ID`) brings its own events.
    if last_id.is_none() {
        for line in running_state(&app, &owner) {
            last_sent = app.clock.now();
            if !send(&tx, &mut shutdown, &mut guest_end, line).await {
                return;
            }
        }
    }
    loop {
        // a disabled User, a revoked token or an ended session closes the stream
        if !app.still_signed_in(&user) {
            return;
        }
        let mut out: Vec<Bytes> = Vec::new();
        // One snapshot of the events and the details owed, so a detail is
        // placed against exactly the events that were there when it was
        // published: right after the event it was anchored to.
        let (events, details) = bus.snapshot(cursor, detail_seen);
        if let Some(d) = details.last() {
            detail_seen = d.generation;
        }
        // unrestricted only; judged now, like the buffered events, and
        // outside the lock
        let mut entitled: HashSet<String> = HashSet::new();
        if !details.is_empty() {
            let names: Vec<String> = details.iter().map(|d| d.database.clone()).collect();
            if let Ok(visible) = app.visibility_of(&owner, &names) {
                entitled = visible
                    .into_iter()
                    .filter(|(_, v)| *v == crate::access::Visibility::Full)
                    .map(|(db, _)| db)
                    .collect();
            }
        }
        let mut pending = details
            .into_iter()
            .filter(|d| entitled.contains(&d.database))
            .peekable();
        let mut flush = |through: u64, out: &mut Vec<Bytes>| {
            while let Some(d) = pending.next_if(|d| d.anchor <= through) {
                out.push(EventBus::render_detail(&d.data));
            }
        };
        match events {
            Some(events) => {
                // details published since the cursor, before its next event
                if let Some(c) = cursor {
                    flush(c, &mut out);
                }
                // the Rule set is read once per Database and event batch, but
                // on every batch, so a revoked rule applies at once
                let mut visible: HashMap<String, bool> = HashMap::new();
                let mut is_admin: Option<bool> = None;
                for e in events {
                    cursor = Some(e.seq);
                    let shown = match &e.audience {
                        Audience::Everyone => true,
                        Audience::Database(db) => *visible.entry(db.clone()).or_insert_with(|| {
                            app.visibility_of(&owner, std::slice::from_ref(db))
                                .is_ok_and(|v| v.contains_key(db))
                        }),
                        Audience::Owners(owners) => owners.contains(&owner),
                        Audience::Admins => *is_admin
                            .get_or_insert_with(|| app.store.is_admin(&owner).unwrap_or(false)),
                        Audience::AdminsAnd(who) => {
                            *who == owner
                                || *is_admin.get_or_insert_with(|| {
                                    app.store.is_admin(&owner).unwrap_or(false)
                                })
                        }
                    };
                    if shown {
                        out.push(bus.render(&e));
                    }
                    flush(e.seq, &mut out);
                }
            }
            None => {
                let newest = bus.newest();
                cursor = Some(newest);
                out.push(bus.render(&Event {
                    seq: newest,
                    kind: EventKind::Resync,
                    audience: Audience::Everyone,
                    data: json!({}),
                }));
                flush(u64::MAX, &mut out);
                // the client reloads its state: what runs now is part of it
                out.extend(running_state(&app, &owner));
            }
        }
        if !out.is_empty() {
            last_sent = app.clock.now();
        }
        for line in out {
            if !send(&tx, &mut shutdown, &mut guest_end, line).await {
                return;
            }
        }
        let deadline = last_sent.saturating_add(bus.keepalive_secs);
        let keepalive = tokio::select! {
            biased;
            // guest access was turned off, and perhaps on again: a Guest's
            // stream ends whatever the switch says now; a User's has no signal
            () = guest_end.fired() => return,
            _ = changed.changed() => false,
            () = app.clock.wait_until(deadline) => true,
            _ = shutdown.wait_for(|stopping| *stopping) => return,
            _ = tx.closed() => return,
        };
        if keepalive {
            last_sent = app.clock.now();
            if !send(
                &tx,
                &mut shutdown,
                &mut guest_end,
                Bytes::from_static(b": keepalive\n\n"),
            )
            .await
            {
                return;
            }
        }
    }
}
