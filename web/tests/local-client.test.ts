import { describe, expect, it, vi } from "vitest";
import { LocalClient, LocalError, type WorkerLike } from "../src/lib/local/client";
import { LocalSearch, type LocalDeps } from "../src/lib/local/controller";
import { handle, type WorkerMessage, type WorkerRequest } from "../src/lib/local/protocol";
import { processLocks } from "../src/lib/local/locks";
import { SyncService } from "../src/lib/local/service";
import { fakeApi, fakeServer, newRoot, tree } from "./local-support";
import type { ModelEvent } from "../src/lib/types";

const BASE = "https://nas.example/app/";
const key = { server: "https://nas.example/app", user: "alice" };

class FakeWorker implements WorkerLike {
  sent: WorkerRequest[] = [];
  terminated = false;
  onmessage: WorkerLike["onmessage"] = null;
  onerror: WorkerLike["onerror"] = null;
  postMessage(m: WorkerRequest) {
    this.sent.push(m);
  }
  terminate() {
    this.terminated = true;
  }
  say(m: WorkerMessage) {
    this.onmessage?.({ data: m });
  }
}

function manualTimers() {
  const timers: { fn: () => void; ms: number; live: boolean }[] = [];
  return {
    timers,
    setTimeout: (fn: () => void, ms: number) => {
      const t = { fn, ms, live: true };
      timers.push(t);
      return t;
    },
    clearTimeout: (h: unknown) => void ((h as { live: boolean }).live = false),
    fire: () => timers.filter((t) => t.live).forEach((t) => ((t.live = false), t.fn())),
  };
}

describe("LocalClient", () => {
  it("is ready when the Worker says so, and requests wait for that", async () => {
    const worker = new FakeWorker();
    const client = new LocalClient(() => worker);
    const stored = client.stored({ key, database: "home" });
    expect(worker.sent).toEqual([]);
    worker.say({ type: "ready" });
    await Promise.resolve();
    await Promise.resolve();
    expect(worker.sent).toHaveLength(1);
    worker.say({ id: (worker.sent[0] as { id: number }).id, type: "result", value: 42 });
    expect(await stored).toBe(42);
  });

  it("is unavailable, not hanging, when the Worker cannot be made", async () => {
    const client = new LocalClient(() => {
      throw new Error("no Worker");
    });
    expect(await client.start()).toEqual({ state: "unavailable", reason: "no-worker" });
    await expect(client.stored({ key, database: "x" })).rejects.toMatchObject({ kind: "unavailable" });
  });

  it("is unavailable when the Worker reports no OPFS", async () => {
    const worker = new FakeWorker();
    const client = new LocalClient(() => worker);
    const started = client.start();
    worker.say({ type: "unavailable", reason: "no-opfs" });
    expect(await started).toEqual({ state: "unavailable", reason: "no-opfs" });
    expect(worker.terminated).toBe(true);
  });

  it("gives up when the Worker never says ready", async () => {
    const t = manualTimers();
    const worker = new FakeWorker();
    const client = new LocalClient(() => worker, { ...t, startTimeoutMs: 1000 });
    const started = client.start();
    expect(t.timers[0]!.ms).toBe(1000);
    t.fire();
    expect(await started).toEqual({ state: "unavailable", reason: "start-timeout" });
  });

  it("is unavailable when the Worker script fails to load", async () => {
    const worker = new FakeWorker();
    const client = new LocalClient(() => worker);
    const started = client.start();
    worker.onerror?.({});
    expect((await started).state).toBe("unavailable");
  });

  it("fails every pending request when the Worker dies, and reports a crash", async () => {
    const worker = new FakeWorker();
    const client = new LocalClient(() => worker);
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    const pending = client.wipe(key);
    worker.onerror?.({});
    await expect(pending).rejects.toMatchObject({ kind: "unavailable" });
    expect(client.state).toEqual({ state: "unavailable", reason: "crashed" });
  });

  it("passes progress on and drops a cancelled request's late answer", async () => {
    const worker = new FakeWorker();
    const client = new LocalClient(() => worker);
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    const progress: number[] = [];
    const controller = new AbortController();
    const done = client.sync({ key, base: BASE, database: "home", foldedNames: false }, (p) => progress.push(p), controller.signal);
    await Promise.resolve();
    const id = (worker.sent[0] as { id: number }).id;
    worker.say({ id, type: "progress", percent: 40 });
    controller.abort();
    worker.say({ id, type: "progress", percent: 60 });
    worker.say({ id, type: "result", value: { status: "synced", lastSynced: 1, storedBytes: 1 } });
    expect(await done).toEqual({ status: "cancelled" });
    expect(progress).toEqual([40]);
    expect(worker.sent.at(-1)).toMatchObject({ op: "cancel", target: id });
  });

  it("a superseded search rejects as cancelled and its late hits are ignored", async () => {
    const worker = new FakeWorker();
    const client = new LocalClient(() => worker);
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    const controller = new AbortController();
    const req = { key, database: "home", query: "a", order: "ranked", now: 1, zone: null };
    const first = client.search(req, controller.signal);
    await Promise.resolve();
    const id = (worker.sent[0] as { id: number }).id;
    controller.abort();
    await expect(first).rejects.toBeInstanceOf(LocalError);
    worker.say({ id, type: "result", value: { hits: [{}], capped: false } });
  });
});

describe("LocalClient busy reports", () => {
  it("passes the Worker's busy and free on, and frees what is busy when the Worker dies", async () => {
    const worker = new FakeWorker();
    const client = new LocalClient(() => worker);
    const seen: string[] = [];
    client.onBusy((database, busy) => seen.push(`${busy ? "busy" : "free"} ${database}`));
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    worker.say({ type: "busy", database: "home" });
    worker.say({ type: "free", database: "home" });
    expect(seen).toEqual(["busy home", "free home"]);
    worker.say({ type: "busy", database: "work" });
    worker.onerror?.({});
    expect(seen.slice(2)).toEqual(["busy work", "free work"]);
  });

  it("tells a listener that comes later about what is busy already", async () => {
    const worker = new FakeWorker();
    const client = new LocalClient(() => worker);
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    worker.say({ type: "busy", database: "home" });
    const seen: string[] = [];
    client.onBusy((database, busy) => seen.push(`${busy ? "busy" : "free"} ${database}`));
    expect(seen).toEqual(["busy home"]);
  });
});

describe("LocalSearch busy reports", () => {
  it("tells the model when the Worker is busy with a Source and when it is free", () => {
    const worker = new FakeWorker();
    const client = new LocalClient(() => worker);
    const events: ModelEvent[] = [];
    const local = new LocalSearch({
      client,
      wipeDirect: async () => {},
      discardDirect: async () => {},
      key,
      base: BASE,
      send: (e) => events.push(e),
      now: () => 5_000_000,
      timeZone: null,
    });
    void client.start();
    worker.say({ type: "busy", database: "home" });
    worker.say({ type: "free", database: "home" });
    expect(events).toEqual([{ LocalEngineBusy: { source: "home" } }, { LocalEngineFree: { source: "home" } }]);
    local.close();
    worker.say({ type: "busy", database: "home" });
    expect(events).toHaveLength(2);
  });
});

describe("the Worker's dispatch", () => {
  it("posts progress then one result, and nothing for a cancelled request", async () => {
    const root = newRoot();
    const server = fakeServer(["aa", "bb"]);
    const service = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: server.fetch, now: () => 5000, busy: () => {} });
    const posted: WorkerMessage[] = [];
    const running = new Map<number, AbortController>();
    await handle(service, { id: 1, op: "sync", request: { key, base: BASE, database: "home", foldedNames: false } }, (m) => posted.push(m), running);
    expect(posted.at(-1)).toMatchObject({ id: 1, type: "result", value: { status: "synced" } });
    expect(posted.some((m) => "type" in m && m.type === "progress")).toBe(true);
    expect(running.size).toBe(0);

    posted.length = 0;
    let at!: () => void;
    const reached = new Promise<void>((r) => (at = r));
    let openIt!: () => void;
    const heldOpen = new Promise<void>((r) => (openIt = r));
    server.gate = async (url) => {
      if (url.includes("/export")) {
        at();
        await heldOpen;
      }
    };
    server.etag = '"v2"';
    const second = handle(service, { id: 2, op: "sync", request: { key, base: BASE, database: "other", foldedNames: false } }, (m) => posted.push(m), running);
    await reached;
    await handle(service, { id: 3, op: "cancel", target: 2 }, (m) => posted.push(m), running);
    openIt();
    await second;
    expect(posted).toEqual([]);
  });

  it("answers an engine failure as an error with its kind", async () => {
    const service = new SyncService({ api: fakeApi(), root: newRoot() as never, locks: processLocks(), fetch: fakeServer([]).fetch, now: () => 1, busy: () => {} });
    const posted: WorkerMessage[] = [];
    await handle(service, { id: 7, op: "search", request: { key, database: "none", query: "a", order: "ranked", now: 1, zone: null } }, (m) => posted.push(m), new Map());
    expect(posted).toEqual([{ id: 7, type: "error", kind: "no-index", message: { id: "sync-error-source" } }]);
  });
});

function controllerSetup(over: Partial<LocalDeps> = {}) {
  const root = newRoot();
  const server = fakeServer(["aa", "bb"]);
  const service = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: server.fetch, now: () => 5_000_000, busy: () => {} });
  const running = new Map<number, AbortController>();
  // A client wired straight to the service (no Worker): same protocol, same cancel semantics.
  const worker = new (class extends FakeWorker {
    override postMessage(m: WorkerRequest) {
      void handle(service, m, (r) => queueMicrotask(() => this.say(r)), running);
    }
  })();
  const client = new LocalClient(() => worker);
  worker.sent = [];
  const events: ModelEvent[] = [];
  const direct: unknown[] = [];
  const discarded: unknown[] = [];
  const deps: LocalDeps = {
    client,
    wipeDirect: async (k) => void direct.push(k),
    discardDirect: async (k, database) => void discarded.push([k, database]),
    key,
    base: BASE,
    send: (e) => events.push(e),
    now: () => 5_000_000,
    timeZone: null,
    ...over,
  };
  const local = new LocalSearch(deps);
  return { local, client, worker, root, server, events, direct, discarded, service };
}

const names = (events: ModelEvent[]) => events.map((e) => (typeof e === "string" ? e : Object.keys(e)[0]));

describe("LocalSearch", () => {
  it("syncs on the model's command and reports progress, the end and the age", async () => {
    const { local, client, worker, events } = controllerSetup({ persist: async () => true });
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    await local.sync("home");
    expect(names(events)).toContain("SyncFinished");
    expect(events).toContainEqual({ SyncFinished: { source: "home" } });
    expect(events).toContainEqual({ SyncProgressChanged: { source: "home", percent: 100 } });
    expect(events).toContainEqual({ LastSyncedChanged: { source: "home", age_secs: 0 } });
    expect(events).toContainEqual({ SourceStorageChanged: { source: "home", problem: null } });
  });

  it("a refused persist() becomes a Refused warning, asked only once", async () => {
    let asked = 0;
    const { local, client, worker, events } = controllerSetup({
      persist: async () => {
        asked++;
        return false;
      },
    });
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    await local.sync("home");
    await local.sync("work");
    await vi.waitFor(() => expect(events).toContainEqual({ SourceStorageChanged: { source: "home", problem: "Refused" } }));
    expect(asked).toBe(1);
  });

  it("a failed sync says so; an unavailable Worker warns Unavailable", async () => {
    const { local, client, events } = controllerSetup();
    // never started and cannot: no Worker
    const broken = new LocalClient(() => {
      throw new Error("x");
    });
    void client;
    const l2 = new LocalSearch({ client: broken, wipeDirect: async () => {}, discardDirect: async () => {}, key, base: BASE, send: (e) => events.push(e), now: () => 1, timeZone: null });
    await l2.sync("home");
    expect(events).toContainEqual({ SyncFailed: { source: "home" } });
    expect(events).toContainEqual({ SourceStorageChanged: { source: "home", problem: "Unavailable" } });
    void local;
  });

  it("a local search answers with the hits and the time, and a missing index warns Evicted", async () => {
    const { local, client, worker, events } = controllerSetup();
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    await local.search({ generation: 3, source: "home", query: "a", order: "ranked" });
    expect(events).toContainEqual({ LocalHitsReceived: { generation: 3, source: "home", hits: [], capped: false } });
    expect(events).toContainEqual({ SourceStorageChanged: { source: "home", problem: "Evicted" } });
    events.length = 0;
    await local.sync("home");
    events.length = 0;
    await local.search({ generation: 4, source: "home", query: "b", order: "ranked" });
    expect(events[0]).toEqual({ LocalHitsReceived: { generation: 4, source: "home", hits: [{ path: "/bb" }], capped: false } });
    expect(names(events)).toContain("SearchTimed");
  });

  it("a newer search of the same Source drops the older one's answer", async () => {
    const { local, client, worker, events } = controllerSetup();
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    await local.sync("home");
    events.length = 0;
    const first = local.search({ generation: 1, source: "home", query: "a", order: "ranked" });
    const second = local.search({ generation: 2, source: "home", query: "b", order: "ranked" });
    await Promise.all([first, second]);
    const answers = events.filter((e) => typeof e === "object" && "LocalHitsReceived" in e) as { LocalHitsReceived: { generation: number } }[];
    expect(answers.map((a) => a.LocalHitsReceived.generation)).toEqual([2]);
  });

  it("restores what is stored and reports its age; an expected index that is gone warns Evicted", async () => {
    const { local, client, worker, events, service } = controllerSetup({ persist: async () => true });
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    await local.sync("home");
    events.length = 0;
    await service.restore({ key, base: BASE, database: "home" });
    await local.restore([
      { id: "home", expected: true },
      { id: "work", expected: true },
      { id: "play", expected: false },
    ]);
    expect(events).toContainEqual({ SearchLocallyRestored: { source: "home", age_secs: 0 } });
    expect(events).toContainEqual({ SourceStorageChanged: { source: "work", problem: "Evicted" } });
    expect(events.some((e) => JSON.stringify(e).includes('"play"'))).toBe(false);
  });

  it("discarding deletes the Database's data and clears the warning", async () => {
    const { local, client, worker, events, root } = controllerSetup();
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    await local.sync("home");
    expect(tree(root).length).toBeGreaterThan(0);
    await local.discard("home");
    expect(tree(root)).toEqual([]);
    expect(events.at(-1)).toEqual({ SourceStorageChanged: { source: "home", problem: null } });
  });

  it("wipes through the Worker when it runs, directly when it does not, and gives up at the limit", async () => {
    const a = controllerSetup();
    const started = a.client.start();
    a.worker.say({ type: "ready" });
    await started;
    await a.local.sync("home");
    await a.local.wipe();
    expect(tree(a.root)).toEqual([]);
    expect(a.direct).toEqual([]);

    const b = controllerSetup();
    await b.local.wipe(); // the Worker never started: no `ready`, so the client is still `starting`
    expect(b.direct).toEqual([key]);

    const t = manualTimers();
    const c = controllerSetup({ wipeDirect: () => new Promise(() => {}), ...t });
    const waiting = c.local.wipe();
    t.fire();
    await expect(waiting).rejects.toThrow("wipe-timeout");
  });

  it("does not report anything after it is closed", async () => {
    const { local, client, worker, events } = controllerSetup();
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    const done = local.sync("home");
    local.close();
    await done;
    expect(events.filter((e) => typeof e === "object" && "SyncFinished" in e)).toEqual([]);
  });

  it("executes only the sync and local-search commands", () => {
    const { local } = controllerSetup();
    expect(local.handle({ CopyToClipboard: { text: "x" } })).toBe(false);
    expect(local.handle({ CancelSync: { source: "home" } })).toBe(true);
  });
});

/** A client that answers as told; what the controller does with each answer is under test. */
function stubClient(over: Record<string, unknown> = {}) {
  return {
    sync: async () => ({ status: "cancelled" }),
    restore: async () => ({ status: "none" }),
    discard: async () => null,
    wipe: async () => null,
    stored: async () => 0,
    search: async () => ({ hits: [], capped: false }),
    start: async () => ({ state: "ready" }),
    state: { state: "ready" },
    close: () => {},
    onBusy: () => () => {},
    ...over,
  } as unknown as LocalDeps["client"];
}

function stubbed(over: Partial<LocalDeps> = {}, client = stubClient()) {
  const events: ModelEvent[] = [];
  const direct: unknown[] = [];
  const discarded: unknown[] = [];
  const local = new LocalSearch({
    client,
    wipeDirect: async (k) => void direct.push(k),
    discardDirect: async (k, d) => void discarded.push([k, d]),
    key,
    base: BASE,
    send: (e) => events.push(e),
    now: () => 5_000_000,
    timeZone: null,
    ...over,
  });
  return { local, events, direct, discarded };
}

describe("LocalSearch and what the Server or the browser says", () => {
  it("a withdrawn list deletes the index: no last-synced age any more, and the sync failed", async () => {
    const { local, client, worker, events, server } = controllerSetup();
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    await local.sync("home");
    events.length = 0;
    server.listStatus = 403;
    server.etag = '"v2"';
    await local.sync("home");
    expect(events).toContainEqual({ LastSyncedChanged: { source: "home", age_secs: null } });
    expect(events).toContainEqual({ SyncFailed: { source: "home" } });
    expect(names(events).indexOf("LastSyncedChanged")).toBeLessThan(names(events).indexOf("SyncFailed"));
  });

  it("a sync another tab's wipe cancelled is a failed sync for the model, which would wait for it forever", async () => {
    const { local, events } = stubbed({}, stubClient({ sync: async () => ({ status: "cancelled" }) }));
    await local.sync("home");
    expect(events).toEqual([{ SyncFailed: { source: "home" } }]);
  });

  it("a sync this controller cancelled says nothing", async () => {
    let finish!: (v: unknown) => void;
    const { local, events } = stubbed({}, stubClient({ sync: () => new Promise((r) => (finish = r)) }));
    const syncing = local.sync("home");
    local.cancelSync("home");
    finish({ status: "cancelled" });
    await syncing;
    expect(events).toEqual([]);
  });

  it("a state from a newer build is a storage problem when the index was expected, never a deletion", async () => {
    const { local, events } = stubbed({}, stubClient({ restore: async () => ({ status: "newer-build" }) }));
    await local.restore([
      { id: "home", expected: true },
      { id: "work", expected: false },
    ]);
    expect(events).toEqual([
      { SearchLocallyRestoring: { source: "home" } },
      { SourceStorageChanged: { source: "home", problem: "Unavailable" } },
      { SearchLocallyRestoreEnded: { source: "home" } },
    ]);
  });

  it("a restore another tab's deletion cancelled warns of nothing and leaves the Source not restored", async () => {
    const { local, events } = stubbed({}, stubClient({ restore: async () => ({ status: "cancelled" }) }));
    await local.restore([
      { id: "home", expected: true },
      { id: "work", expected: false },
    ]);
    expect(events.some((e) => "SourceStorageChanged" in (e as object) || "SearchLocallyRestored" in (e as object))).toBe(false);
    expect(events).toContainEqual({ LastSyncedChanged: { source: "home", age_secs: null } });
  });

  it("a failed sync of a newer build's state warns Unavailable", async () => {
    const { local, events } = stubbed({}, stubClient({ sync: async () => ({ status: "failed", kind: "newer-build", message: null }) }));
    await local.sync("home");
    expect(events).toContainEqual({ SourceStorageChanged: { source: "home", problem: "Unavailable" } });
  });

  it("a failed discard in the Worker deletes directly, and only then clears the warning", async () => {
    const { local, events, discarded } = stubbed({}, stubClient({ discard: async () => Promise.reject(new Error("wasm trap")) }));
    await local.discard("home");
    expect(discarded).toEqual([[key, "home"]]);
    expect(events.at(-1)).toEqual({ SourceStorageChanged: { source: "home", problem: null } });
  });

  it("a discard that cannot be done at all reports the storage as unavailable instead of clearing the warning", async () => {
    const { local, events } = stubbed(
      { discardDirect: async () => Promise.reject(new Error("locked")) },
      stubClient({ discard: async () => Promise.reject(new Error("wasm trap")) }),
    );
    await local.discard("home");
    expect(events).toEqual([{ SourceStorageChanged: { source: "home", problem: "Unavailable" } }]);
  });

  it("after sign-out began, commands do nothing", async () => {
    const sync = vi.fn(async () => ({ status: "cancelled" }));
    const search = vi.fn(async () => ({ hits: [], capped: false }));
    const { local, events } = stubbed({}, stubClient({ sync, search }));
    await local.wipe();
    local.handle({ SyncSource: { source: "home", trigger: "Manual" } });
    local.handle({ SyncNow: { source: "home" } });
    local.handle({ RunLocalSearch: { generation: 1, source: "home", query: "a", order: "Ranked" } } as never);
    await Promise.resolve();
    expect(sync).not.toHaveBeenCalled();
    expect(search).not.toHaveBeenCalled();
    expect(events).toEqual([]);
  });
});

describe("LocalSearch signing out", () => {
  it("a Worker that does not answer in time is ended, and the files are deleted from the page", async () => {
    const worker = new FakeWorker();
    const client = new LocalClient(() => worker);
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    const t = manualTimers();
    const { local, direct } = stubbed({ ...t }, client as never);
    const waiting = local.wipe();
    await vi.waitFor(() => expect(worker.sent.some((m) => m.op === "wipe")).toBe(true));
    t.fire();
    await waiting;
    expect(worker.terminated).toBe(true);
    expect(direct).toEqual([key]);
  });

  it("gives up when the direct deletion is stuck too", async () => {
    const worker = new FakeWorker();
    const client = new LocalClient(() => worker);
    const started = client.start();
    worker.say({ type: "ready" });
    await started;
    const t = manualTimers();
    const direct = vi.fn(() => new Promise<void>(() => {}));
    const { local } = stubbed({ ...t, wipeDirect: direct }, client as never);
    const waiting = local.wipe();
    const failed = expect(waiting).rejects.toThrow("wipe-timeout");
    await vi.waitFor(() => expect(worker.sent.some((m) => m.op === "wipe")).toBe(true));
    t.fire();
    await vi.waitFor(() => expect(direct).toHaveBeenCalled());
    t.fire();
    await failed;
  });
});

describe("wiping from the page", () => {
  it("a browser that gives no file system has nothing stored: that is not a failure", async () => {
    const { wipeDirect } = await import("../src/lib/local/browser");
    await expect(wipeDirect(key, { getDirectory: () => Promise.reject(new Error("SecurityError")) })).resolves.toBeUndefined();
    await expect(wipeDirect(key, undefined)).resolves.toBeUndefined();
  });
});

describe("LocalSearch and an index that is gone", () => {
  const searchCommand = { generation: 4, source: "home", query: "a", order: "Ranked" } as never;
  const gone = (kind: string) => stubClient({ search: async () => Promise.reject(new LocalError(kind)) });

  it("an index another tab removed sends the model back to the Server, before its empty answer, and warns of nothing", async () => {
    const { local, events } = stubbed({}, gone("index-removed"));
    await local.search(searchCommand);
    expect(events).toEqual([
      { LastSyncedChanged: { source: "home", age_secs: null } },
      { LocalHitsReceived: { generation: 4, source: "home", hits: [], capped: false } },
    ]);
  });

  it("an index nothing announced the removal of is evicted: back to the Server, with the warning", async () => {
    const { local, events } = stubbed({}, gone("no-index"));
    await local.search(searchCommand);
    expect(events).toEqual([
      { LastSyncedChanged: { source: "home", age_secs: null } },
      { LocalHitsReceived: { generation: 4, source: "home", hits: [], capped: false } },
      { SourceStorageChanged: { source: "home", problem: "Evicted" } },
    ]);
  });
});

describe("LocalSearch discarding from the page", () => {
  it("gives up on a direct deletion that never ends, as unavailable", async () => {
    const t = manualTimers();
    const { local, events } = stubbed(
      { ...t, discardDirect: () => new Promise(() => {}) },
      stubClient({ discard: async () => Promise.reject(new Error("wasm trap")) }),
    );
    const discarding = local.discard("home");
    await vi.waitFor(() => expect(t.timers.some((x) => x.live)).toBe(true));
    t.fire();
    await discarding;
    expect(events).toEqual([{ SourceStorageChanged: { source: "home", problem: "Unavailable" } }]);
  });
});

describe("LocalSearch and a session that ended", () => {
  it("a sync that failed as signed out only fails: no storage warning, nothing deleted", async () => {
    const { local, events, discarded, direct } = stubbed({}, stubClient({ sync: async () => ({ status: "failed", kind: "signed-out", message: null }) }));
    await local.sync("home");
    expect(events).toEqual([{ SyncFailed: { source: "home" } }]);
    expect(discarded).toEqual([]);
    expect(direct).toEqual([]);
  });
});
