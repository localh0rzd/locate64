//! The SSE stream of "Index updated" and Update progress events, through
//! `/api/v1/events`. Every read of a stream is bounded by a timeout.
use crate::common;

use crate::support;

use locate64_server::{
    Effect, EventSettings, ManualClock, Permission, Seed, SeedDatabase, SeedRoot, SeedRule,
    SeedUser, Server, ServerOptions, UpdateSettings,
};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

const T0: u64 = 1_767_225_600;

struct Harness {
    _server: locate64_server::RunningServer,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    http: reqwest::Client,
    base: String,
    admin: String,
    kid: String,
    /// Sees only `/r/sub` of `main`.
    limited: String,
    clock: Arc<ManualClock>,
}

/// Holds an Update where a hook runs, until opened. Opens in `Drop`, so a
/// test that fails while holding an Update does not hang the binary.
#[derive(Default)]
struct Gate {
    shared: Arc<GateShared>,
}

#[derive(Default)]
struct GateShared {
    open: std::sync::Mutex<bool>,
    changed: std::sync::Condvar,
    /// Hook calls that have reached the gate.
    entered: std::sync::atomic::AtomicUsize,
}

impl GateShared {
    fn open(&self) {
        *self.open.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.changed.notify_all();
    }
}

impl Gate {
    fn hook(&self) -> Arc<dyn Fn(&str) + Send + Sync> {
        let gate = self.shared.clone();
        Arc::new(move |_| {
            gate.entered
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut open = gate.open.lock().unwrap_or_else(|e| e.into_inner());
            while !*open {
                open = gate.changed.wait(open).unwrap_or_else(|e| e.into_inner());
            }
        })
    }

    fn open(&self) {
        self.shared.open();
    }

    fn entered(&self) -> usize {
        self.shared
            .entered
            .load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.shared.open();
    }
}

/// One server event.
#[derive(Debug)]
struct Event {
    id: Option<String>,
    name: String,
    data: Value,
}

struct Sse(reqwest::Response, String);

impl Sse {
    /// The next block of the stream (an event or a comment), or `None` when
    /// nothing arrives within `within`.
    async fn block(&mut self, within: Duration) -> Option<String> {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            if let Some(end) = self.1.find("\n\n") {
                let block = self.1[..end].to_string();
                self.1.drain(..end + 2);
                return Some(block);
            }
            let chunk = tokio::time::timeout_at(deadline, self.0.chunk())
                .await
                .ok()?
                .unwrap()?;
            self.1.push_str(std::str::from_utf8(&chunk).unwrap());
        }
    }

    /// The next real event, skipping comments.
    async fn event(&mut self, within: Duration) -> Option<Event> {
        loop {
            let block = self.block(within).await?;
            let mut id = None;
            let mut name = String::from("message");
            let mut data = String::new();
            for line in block.lines() {
                if let Some(v) = line.strip_prefix("id:") {
                    id = Some(v.trim().to_string());
                } else if let Some(v) = line.strip_prefix("event:") {
                    name = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("data:") {
                    data.push_str(v.trim());
                }
            }
            if data.is_empty() && name == "message" {
                continue; // a comment
            }
            return Some(Event {
                id,
                name,
                data: serde_json::from_str(&data).unwrap_or(Value::Null),
            });
        }
    }

    /// Events until `name` arrives (inclusive).
    async fn until(&mut self, name: &str) -> Vec<Event> {
        let mut out = Vec::new();
        loop {
            let e = self
                .event(Duration::from_secs(10))
                .await
                .unwrap_or_else(|| panic!("no `{name}` event; got {out:?}"));
            let done = e.name == name;
            out.push(e);
            if done {
                return out;
            }
        }
    }
}

async fn harness(events: EventSettings) -> Harness {
    harness_with(events, UpdateSettings::default()).await
}

async fn harness_with(events: EventSettings, updates: UpdateSettings) -> Harness {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let databases = ["main", "secret"]
        .iter()
        .map(|name| {
            let scan = fixtures.path().join("scan").join(name);
            std::fs::create_dir_all(&scan).unwrap();
            std::fs::write(scan.join("new.bin"), b"12345").unwrap();
            let index = fixtures.path().join(format!("{name}.l64"));
            std::fs::write(
                &index,
                common::bytes_of_version(
                    vec![common::dir("/r", 1), common::file("/r/old.bin", 1, 2)],
                    11,
                ),
            )
            .unwrap();
            SeedDatabase {
                name: name.to_string(),
                index_source: Some(index),
                roots: vec![SeedRoot {
                    scan_path: scan,
                    published_path: "/r".into(),
                    exclude: vec![],
                    global_exclude: true,
                }],
                ..SeedDatabase::default()
            }
        })
        .collect();
    let clock = Arc::new(ManualClock::new(T0));
    let server = Server::start_with_clock(
        ServerOptions {
            events,
            updates: UpdateSettings {
                scheduler_tick: Duration::from_millis(10),
                ..updates
            },
            ..ServerOptions::new(
                state.path().to_path_buf(),
                Seed {
                    admin_password: Some("pw".into()),
                    databases,
                    users: vec![
                        SeedUser {
                            name: "limited".into(),
                            password: Some("limpw".into()),
                            disabled: None,
                            rules: Some(vec![SeedRule {
                                database: "main".into(),
                                path: Some("/r/sub".into()),
                                effect: Effect::Allow,
                                permission: Permission::Metadata,
                            }]),
                        },
                        SeedUser {
                            name: "kid".into(),
                            password: Some("kidpw".into()),
                            disabled: None,
                            rules: Some(vec![SeedRule {
                                database: "main".into(),
                                path: None,
                                effect: Effect::Allow,
                                permission: Permission::Metadata,
                            }]),
                        },
                    ],
                    ..Seed::default()
                },
            )
        },
        clock.clone(),
    )
    .await
    .unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let admin = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let kid = support::api_token_for(&http, &base, "kid", "kidpw", "t").await;
    let limited = support::api_token_for(&http, &base, "limited", "limpw", "t").await;
    Harness {
        _server: server,
        _dirs: (fixtures, state),
        http,
        base,
        admin,
        kid,
        limited,
        clock,
    }
}

impl Harness {
    async fn subscribe(&self, token: &str, last_event_id: Option<&str>) -> Sse {
        let r = self.try_subscribe(token, last_event_id).await;
        assert_eq!(r.status(), 200);
        Sse(r, String::new())
    }

    async fn try_subscribe(&self, token: &str, last_event_id: Option<&str>) -> reqwest::Response {
        let mut r = self
            .http
            .get(format!("{}/api/v1/events", self.base))
            .bearer_auth(token);
        if let Some(id) = last_event_id {
            r = r.header("last-event-id", id);
        }
        let r = tokio::time::timeout(Duration::from_secs(5), r.send())
            .await
            .expect("headers in time")
            .unwrap();
        if r.status() == 200 {
            assert!(
                r.headers()["content-type"]
                    .to_str()
                    .unwrap()
                    .starts_with("text/event-stream")
            );
        }
        r
    }

    async fn update(&self, database: &str) {
        let r = self
            .http
            .post(format!(
                "{}/api/v1/admin/databases/{database}/update",
                self.base
            ))
            .bearer_auth(&self.admin)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 202);
    }

    async fn stop(&self, database: &str) -> u16 {
        self.http
            .delete(format!(
                "{}/api/v1/admin/databases/{database}/update",
                self.base
            ))
            .bearer_auth(&self.admin)
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    }

    /// Waits until the Database has no Update in progress; its events are
    /// all published by then.
    async fn wait_until_idle(&self, database: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let v: Value = self
                .http
                .get(format!("{}/api/v1/databases", self.base))
                .bearer_auth(&self.admin)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            let state = v
                .as_array()
                .unwrap()
                .iter()
                .find(|d| d["name"] == database)
                .unwrap()["update_state"]
                .clone();
            if state != "queued" && state != "running" {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the Update did not finish"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn index_version(&self, database: &str) -> u64 {
        let v: Value = self
            .http
            .get(format!("{}/api/v1/databases", self.base))
            .bearer_auth(&self.admin)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        v.as_array()
            .unwrap()
            .iter()
            .find(|d| d["name"] == database)
            .unwrap()["index_version"]
            .as_u64()
            .unwrap()
    }
}

/// The sequence part of an id `<boot>-<seq>`.
fn seq(id: &str) -> u64 {
    id.rsplit_once('-').unwrap().1.parse().unwrap()
}

fn names(events: &[Event]) -> Vec<&str> {
    events.iter().map(|e| e.name.as_str()).collect()
}

#[tokio::test]
async fn an_update_sends_progress_and_then_index_updated_with_the_new_version() {
    let h = harness(EventSettings::default()).await;
    let mut sse = h.subscribe(&h.admin, None).await;
    h.update("main").await;

    let events = sse.until("index_updated").await;
    let names = names(&events);
    assert_eq!(names.first(), Some(&"update_started"));
    assert!(names.contains(&"update_progress"), "{names:?}");
    let finished = names.iter().position(|n| *n == "update_finished").unwrap();
    assert_eq!(finished, names.len() - 2, "{names:?}");
    let last = events.last().unwrap();
    assert_eq!(last.data["database"], "main");
    let version = last.data["index_version"].as_u64().unwrap();
    assert_ne!(version, 11);
    assert_eq!(version, h.index_version("main").await);
}

#[tokio::test]
async fn a_user_receives_no_events_of_a_database_they_cannot_see() {
    let h = harness(EventSettings::default()).await;
    let mut kid = h.subscribe(&h.kid, None).await;
    let mut admin = h.subscribe(&h.admin, None).await;
    h.update("secret").await;
    let seen = admin.until("index_updated").await;
    assert!(seen.iter().all(|e| e.data["database"] == "secret"));
    h.update("main").await;

    let seen = kid.until("index_updated").await;
    assert!(
        seen.iter().all(|e| e.data["database"] == "main"),
        "{seen:?}"
    );
    assert_eq!(seen[0].name, "update_started");
}

#[tokio::test]
async fn a_failed_update_sends_a_failed_event_and_no_index_updated() {
    let h = harness(EventSettings::default()).await;
    std::fs::remove_dir_all(h._dirs.0.path().join("scan").join("main")).unwrap();
    let mut sse = h.subscribe(&h.admin, None).await;
    h.update("main").await;

    let events = sse.until("update_failed").await;
    // the Admin also gets `update_detail`, which is timing-dependent noise here
    let events: Vec<Event> = events
        .into_iter()
        .filter(|e| e.name != "update_detail")
        .collect();
    assert_eq!(
        names(&events),
        ["update_started", "update_progress", "update_failed"]
    );
    assert_eq!(events[2].data["database"], "main");
    assert!(sse.event(Duration::from_millis(300)).await.is_none());
}

#[tokio::test]
async fn reconnecting_with_last_event_id_replays_the_missed_events() {
    let h = harness(EventSettings::default()).await;
    let mut first = h.subscribe(&h.admin, None).await;
    h.update("main").await;
    let all: Vec<Event> = first
        .until("index_updated")
        .await
        .into_iter()
        .filter(|e| e.name != "update_detail")
        .collect();
    let ids: Vec<String> = all.iter().map(|e| e.id.clone().unwrap()).collect();
    let seqs: Vec<u64> = ids.iter().map(|i| seq(i)).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "{ids:?}");
    drop(first);

    let mut again = h.subscribe(&h.admin, Some(&ids[0])).await;
    let replayed = again.until("index_updated").await;
    assert_eq!(
        replayed
            .iter()
            .map(|e| e.id.clone().unwrap())
            .collect::<Vec<_>>(),
        ids[1..]
    );
    assert_eq!(names(&replayed), names(&all[1..]));
}

#[tokio::test]
async fn a_gap_beyond_the_replay_buffer_sends_a_resync_event() {
    let h = harness(EventSettings {
        replay_buffer: 2,
        ..EventSettings::default()
    })
    .await;
    // No live stream reads this Update: one that falls behind by more than
    // the buffer gets a `resync` in place of the events it missed, which
    // would make this test depend on scheduling.
    h.update("main").await;
    h.wait_until_idle("main").await;
    // an id from another run gives a `resync` with the newest id of this run
    let mut probe = h.subscribe(&h.admin, Some("other-1")).await;
    let latest = probe.event(Duration::from_secs(5)).await.unwrap();
    assert_eq!(latest.name, "resync");
    let latest = latest.id.unwrap();
    assert!(
        seq(&latest) > 3,
        "the Update published more events than the buffer holds"
    );
    let first_id = format!("{}-1", latest.rsplit_once('-').unwrap().0);

    let mut again = h.subscribe(&h.admin, Some(&first_id)).await;
    let e = again.event(Duration::from_secs(5)).await.unwrap();
    assert_eq!(e.name, "resync");
    // the stream carries on from the newest event
    assert_eq!(e.id.as_deref(), Some(latest.as_str()));
    h.update("main").await;
    // the next event, whatever it is (a `resync` too if this stream lags),
    // is newer
    let mut next = again.event(Duration::from_secs(10)).await.unwrap();
    while next.name == "update_detail" {
        next = again.event(Duration::from_secs(10)).await.unwrap();
    }
    assert!(seq(next.id.as_ref().unwrap()) > seq(&latest));
}

#[tokio::test]
async fn keepalives_arrive_at_the_configured_interval_of_the_clock() {
    let h = harness(EventSettings {
        keepalive: Duration::from_secs(15),
        ..EventSettings::default()
    })
    .await;
    let mut sse = h.subscribe(&h.admin, None).await;
    assert!(sse.block(Duration::from_millis(300)).await.is_none());
    h.clock.advance(Duration::from_secs(14));
    assert!(sse.block(Duration::from_millis(300)).await.is_none());
    h.clock.advance(Duration::from_secs(1));
    let block = sse.block(Duration::from_secs(5)).await.unwrap();
    assert!(block.starts_with(':'), "{block}");
    // and then it waits for another interval
    assert!(sse.block(Duration::from_millis(300)).await.is_none());
}

#[tokio::test]
async fn the_event_stream_needs_authentication() {
    let h = harness(EventSettings::default()).await;
    let r = h
        .http
        .get(format!("{}/api/v1/events", h.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn an_id_from_another_run_of_the_server_sends_a_resync_event() {
    let h = harness(EventSettings::default()).await;
    let mut first = h.subscribe(&h.admin, None).await;
    h.update("main").await;
    let all = first.until("index_updated").await;
    let id = all[0].id.clone().unwrap();
    // same sequence number, but from a run with another boot id
    let (_, number) = id.rsplit_once('-').unwrap();
    let foreign = format!("0000-{number}");
    let mut again = h.subscribe(&h.admin, Some(&foreign)).await;
    let e = again.event(Duration::from_secs(5)).await.unwrap();
    assert_eq!(e.name, "resync");
    let mut garbage = h.subscribe(&h.admin, Some("12345")).await;
    let e = garbage.event(Duration::from_secs(5)).await.unwrap();
    assert_eq!(e.name, "resync");
}

#[tokio::test]
async fn a_user_may_hold_only_so_many_event_streams() {
    let h = harness(EventSettings {
        max_streams_per_user: 2,
        ..EventSettings::default()
    })
    .await;
    let a = h.subscribe(&h.kid, None).await;
    let _b = h.subscribe(&h.kid, None).await;
    let r = h.try_subscribe(&h.kid, None).await;
    assert_eq!(r.status(), 429);
    // another User is not affected, and closing a stream frees a slot
    let _admin = h.subscribe(&h.admin, None).await;
    drop(a);
    let mut freed = None;
    for _ in 0..100 {
        let r = h.try_subscribe(&h.kid, None).await;
        if r.status() == 200 {
            freed = Some(r);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(freed.is_some(), "the slot was never freed");
}

#[tokio::test]
async fn shutdown_ends_a_stream_whose_client_is_not_reading() {
    let h = harness(EventSettings::default()).await;
    let Harness {
        _server,
        _dirs,
        http,
        base,
        admin,
        ..
    } = h;
    let _unread = http
        .get(format!("{base}/api/v1/events"))
        .bearer_auth(&admin)
        .send()
        .await
        .unwrap();
    // NOTE: this covers a stream that is idle. A send blocked on the full
    // 16-line channel is impractical to provoke over a real socket: the
    // kernel and hyper buffer thousands of events (each Update makes four)
    // before the channel backs up. That path is the same `select!` against
    // the shutdown signal, so it ends the same way.
    tokio::time::timeout(Duration::from_secs(5), _server.shutdown())
        .await
        .expect("shutdown did not wait for the open stream for long");
    drop(_dirs);
}

#[test]
fn the_keepalive_and_stream_limit_have_settings_and_variables() {
    let env = |k: &str| match k {
        "LOCATE64_SSE_KEEPALIVE_SECONDS" => Some("7".to_string()),
        _ => None,
    };
    let o = ServerOptions::resolve(Some("sse_max_streams_per_user = 3\n"), &env).unwrap();
    assert_eq!(o.events.keepalive, Duration::from_secs(7));
    assert_eq!(o.events.max_streams_per_user, 3);
    let zero = |k: &str| (k == "LOCATE64_SSE_KEEPALIVE_SECONDS").then(|| "0".to_string());
    assert!(ServerOptions::resolve(None, &zero).is_err());
}

#[tokio::test]
async fn disabling_the_user_ends_their_open_stream() {
    let h = harness(EventSettings::default()).await;
    let mut kid = h.subscribe(&h.kid, None).await;
    let mut admin = h.subscribe(&h.admin, None).await;
    let r = h
        .http
        .patch(format!("{}/api/v1/users/kid", h.base))
        .bearer_auth(&h.admin)
        .json(&serde_json::json!({"disabled": true}))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.status());
    h.update("main").await;
    admin.until("index_updated").await;

    // the stream is closed without an event of the Update
    let end = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match kid.0.chunk().await {
                Ok(Some(c)) => assert!(
                    !String::from_utf8_lossy(&c).contains("event:"),
                    "an event reached a disabled User"
                ),
                _ => return,
            }
        }
    })
    .await;
    assert!(end.is_ok(), "the stream stayed open");
}

#[tokio::test]
async fn the_admin_gets_update_detail_and_a_restricted_user_only_the_phase() {
    let h = harness(EventSettings::default()).await;
    let mut admin = h.subscribe(&h.admin, None).await;
    let mut kid = h.subscribe(&h.kid, None).await;
    let mut limited = h.subscribe(&h.limited, None).await;
    h.update("main").await;

    let seen = admin.until("index_updated").await;
    let details: Vec<_> = seen.iter().filter(|e| e.name == "update_detail").collect();
    assert!(!details.is_empty(), "{seen:?}");
    // a detail comes after `update_started` and before the end of the Update
    let at = |n: &str| names(&seen).iter().position(|x| *x == n).unwrap();
    let first_detail = at("update_detail");
    assert!(at("update_started") < first_detail, "{seen:?}");
    assert!(
        seen.iter()
            .rposition(|e| e.name == "update_detail")
            .unwrap()
            < at("update_finished"),
        "{seen:?}"
    );
    let first = &details[0].data;
    assert_eq!(first["database"], "main");
    // only the newest snapshot is held, so a slow reader may skip phases
    assert!(["scanning", "building", "writing"].contains(&first["phase"].as_str().unwrap()));
    assert_eq!(first["previous_entries"], 2);
    for k in [
        "files",
        "folders",
        "bytes",
        "errors",
        "recent_dir",
        "started",
    ] {
        assert!(!first[k].is_null(), "{k} in {first}");
    }
    // detail events carry no id: they are not replayable
    assert!(details.iter().all(|e| e.id.is_none()));
    // the phase-only event is there for everyone
    let progress: Vec<_> = seen
        .iter()
        .filter(|e| e.name == "update_progress")
        .collect();
    assert_eq!(progress[0].data["phase"], "scanning");
    assert!(progress[0].data.get("files").is_none());

    // a whole-Database grant is unrestricted, so it gets the detail too
    let seen = kid.until("index_updated").await;
    assert!(names(&seen).contains(&"update_detail"), "{seen:?}");

    let seen = limited.until("index_updated").await;
    assert!(!names(&seen).contains(&"update_detail"), "{seen:?}");
    assert!(names(&seen).contains(&"update_progress"));
    assert!(seen.iter().all(|e| e.data.get("files").is_none()));
}

#[tokio::test]
async fn update_detail_is_not_replayed_after_a_reconnect() {
    let hold = Gate::default();
    let h = harness_with(
        EventSettings::default(),
        UpdateSettings {
            after_write: Some(hold.hook()),
            ..UpdateSettings::default()
        },
    )
    .await;
    let mut live = h.subscribe(&h.admin, None).await;
    h.update("main").await;
    // a detail may come before or after the buffered events of the same wake
    let mut seen = live.until("update_progress").await;
    if !names(&seen).contains(&"update_detail") {
        seen.extend(live.until("update_detail").await);
    }
    let started = seen.iter().find(|e| e.name == "update_started").unwrap();
    let before = seq(started.id.as_ref().unwrap()) - 1;
    let id = format!(
        "{}-{before}",
        started.id.as_ref().unwrap().rsplit_once('-').unwrap().0
    );

    // the Update is held after writing, so its details have all been sent
    let mut again = h.subscribe(&h.admin, Some(&id)).await;
    let mut replayed = Vec::new();
    while let Some(e) = again.event(Duration::from_millis(400)).await {
        replayed.push(e);
    }
    let replayed_names = names(&replayed);
    assert!(
        replayed_names.contains(&"update_started"),
        "{replayed_names:?}"
    );
    assert!(
        !replayed_names.contains(&"update_detail"),
        "{replayed_names:?}"
    );
    hold.open();
}

#[tokio::test]
async fn a_stopped_update_sends_update_cancelled_and_no_index_updated() {
    let hold = Gate::default();
    let h = harness_with(
        EventSettings::default(),
        UpdateSettings {
            before_scan: Some(hold.hook()),
            ..UpdateSettings::default()
        },
    )
    .await;
    let mut admin = h.subscribe(&h.admin, None).await;
    let mut limited = h.subscribe(&h.limited, None).await;
    h.update("main").await;
    admin.until("update_progress").await;
    let before = h.index_version("main").await;

    assert_eq!(h.stop("main").await, 202);
    hold.open();
    let seen = admin.until("update_cancelled").await;
    assert_eq!(seen.last().unwrap().data["database"], "main");
    assert!(!names(&seen).contains(&"update_failed"));
    assert!(admin.event(Duration::from_millis(300)).await.is_none());
    assert_eq!(h.index_version("main").await, before);

    let seen = limited.until("update_cancelled").await;
    assert!(!names(&seen).contains(&"update_detail"), "{seen:?}");
}

#[test]
fn a_gate_dropped_by_a_failing_test_releases_the_held_hook() {
    let gate = Gate::default();
    let hook = gate.hook();
    let (done, released) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        hook("main");
        let _ = done.send(());
    });
    // the hook is parked in the gate before the "test" fails
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while gate.entered() == 0 {
        assert!(std::time::Instant::now() < deadline, "the hook never ran");
        std::thread::yield_now();
    }
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _gate = gate;
        panic!("a test assertion failed while the Update was held");
    }));
    assert!(failed.is_err());
    released
        .recv_timeout(Duration::from_secs(10))
        .expect("the held hook was not released");
}
