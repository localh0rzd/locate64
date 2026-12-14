import { afterEach, describe, expect, it, vi } from "vitest";
import { processLocks } from "../src/lib/local/locks";
import { ChunkBackend, nameOf } from "../src/lib/local/opfs";
import { probeStorage } from "../src/lib/local/probe";
import { databaseLockName, discardData, userLockName, wipeUserData } from "../src/lib/local/wipe";
import { SyncService, type SyncRequest } from "../src/lib/local/service";
import { DomError, INDEX_VERSION, anyOpenHandle, fakeApi, fakeServer, newRoot, nodeAt, tree } from "./local-support";

const BASE = "https://nas.example/app/";
const alice = { server: "https://nas.example/app", user: "alice" };
const bob = { server: "https://nas.example/app", user: "bob" };

function setup(list = ["aa", "bb", "cc"], busy: (database: string, busy: boolean) => void = () => {}) {
  let clock = 1_000_000;
  const root = newRoot(() => clock);
  const api = fakeApi();
  const server = fakeServer(list);
  const channelListeners: ((m: { server: string; user: string; database?: string; removedAt?: number }) => void)[] = [];
  const posted: { server: string; user: string; database?: string; removedAt?: number }[] = [];
  const service = new SyncService({
    api,
    root: root as never,
    locks: processLocks(),
    fetch: server.fetch,
    now: () => clock,
    channel: { post: (m) => posted.push(m), onMessage: (l) => channelListeners.push(l) },
    busy,
  });
  const request = (key = alice, database = "home"): SyncRequest => ({ key, base: BASE, database, foldedNames: false });
  return { root, api, server, service, request, posted, channelListeners, advance: (ms: number) => (clock += ms) };
}

describe("the Worker's busy state", () => {
  it("is busy while a sync assembles the index and while a restore loads it, free in between and after", async () => {
    const reports: string[] = [];
    const busy = (database: string, on: boolean) => void reports.push(`${on ? "busy" : "free"} ${database}`);
    const { service, request, root } = setup(["aa", "bb", "cc"], busy);
    await service.sync(request(), undefined, () => {});
    expect(reports).toEqual(["busy home", "free home"]);
    reports.length = 0;
    // A new session: the index is stored but not loaded.
    const fresh = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: fakeServer([]).fetch, now: () => 1, busy });
    await fresh.restore({ key: alice, base: BASE, database: "home" });
    expect(reports).toEqual(["busy home", "free home"]);
  });

  it("is free again after a restore that fails", async () => {
    const reports: string[] = [];
    const busy = (database: string, on: boolean) => void reports.push(`${on ? "busy" : "free"} ${database}`);
    const { service, request, root } = setup(["aa", "bb", "cc"], busy);
    await service.sync(request(), undefined, () => {});
    reports.length = 0;
    const api = fakeApi();
    api.engine.restore = () => {
      throw new Error("engine failed");
    };
    const fresh = new SyncService({ api, root: root as never, locks: processLocks(), fetch: fakeServer([]).fetch, now: () => 1, busy });
    await fresh.restore({ key: alice, base: BASE, database: "home" }).catch(() => {});
    expect(reports).toEqual(["busy home", "free home"]);
  });
});

describe("syncing into OPFS", () => {
  it("fetches the Chunks, stores them under the User, saves the state and makes the index searchable", async () => {
    const { service, request, root, server, api } = setup();
    const progress: number[] = [];
    const outcome = await service.sync(request(), undefined, (p) => progress.push(p));
    expect(outcome).toMatchObject({ status: "synced", lastSynced: 1000 });
    expect(progress.at(-1)).toBe(100);
    expect(progress[0]).toBe(0);
    const files = tree(root);
    expect(files.filter((f) => f.includes("/chunks/"))).toHaveLength(3);
    expect(files.some((f) => /\/state\.1$/.test(f))).toBe(true);
    // Chunks and the list are asked for below the base path, with the encoded Database.
    expect(server.requests[0]!.url).toBe("https://nas.example/app/api/v1/databases/home/export");
    expect(server.requests.some((r) => r.url === "https://nas.example/app/api/v1/chunks/aa")).toBe(true);
    expect(service.search({ key: alice, database: "home", query: "b", order: "ranked", now: 1, zone: null }).hits).toEqual([{ path: "/bb" }]);
    expect(api.searches).toHaveLength(1);
    expect(anyOpenHandle(root)).toBe(false);
    expect(await service.stored({ key: alice, database: "home" })).toBe(24);
  });

  it("is keyed by Server and User: another User sees nothing", async () => {
    const { service, request } = setup();
    await service.sync(request(), undefined, () => {});
    await expect(async () => service.search({ key: bob, database: "home", query: "a", order: "ranked", now: 1, zone: null })).rejects.toMatchObject({ kind: "no-index" });
    expect(await service.stored({ key: bob, database: "home" })).toBe(0);
    expect(await service.restore({ key: bob, base: BASE, database: "home" })).toEqual({ status: "none" });
    const other = { server: "https://other.example", user: "alice" };
    expect(await service.stored({ key: other, database: "home" })).toBe(0);
  });

  it("asks only for a changed list the second time, and says up to date", async () => {
    const { service, request, server, advance } = setup();
    await service.sync(request(), undefined, () => {});
    advance(60_000);
    const again = await service.sync(request(), undefined, () => {});
    expect(again).toMatchObject({ status: "up-to-date", lastSynced: 1060 });
    expect(server.requests.filter((r) => r.url.includes("/export")).at(-1)!.headers["If-None-Match"]).toBe('"v1"');
    expect(server.requests.filter((r) => r.url.includes("/chunks/"))).toHaveLength(3);
  });

  it("a refresh that finds nothing new keeps the saved state as it was but for last_synced, so it restores again and again", async () => {
    const { service, request, root, server } = setup();
    await service.sync(request(), undefined, () => {});
    const stored = () => new TextDecoder().decode((nodeAt(root, tree(root).find((f) => /\/state\.\d+$/.test(f))!) as any).data);
    const before = stored();
    expect(before).toContain(`"index_version":${INDEX_VERSION}`);
    for (const visit of [1, 2, 3]) {
      // A reload: a new Worker restores what is stored, then the page syncs, and the Server says nothing changed.
      const tab = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: server.fetch, now: () => 1_000_000 + visit * 60_000, busy: () => {} });
      expect(await tab.restore({ key: alice, base: BASE, database: "home" })).toMatchObject({ status: "restored" });
      expect(await tab.sync(request(), undefined, () => {})).toMatchObject({ status: "up-to-date" });
      expect(stored()).toBe(before.replace('"last_synced":1000', `"last_synced":${1000 + 60 * visit}`));
    }
  });

  it("fetches only the Chunks it lacks for a new version", async () => {
    const { service, request, server } = setup();
    await service.sync(request(), undefined, () => {});
    server.list = ["aa", "bb", "dd"];
    server.etag = '"v2"';
    const before = server.requests.length;
    const outcome = await service.sync(request(), undefined, () => {});
    expect(outcome.status).toBe("synced");
    expect(server.requests.slice(before).filter((r) => r.url.includes("/chunks/")).map((r) => r.url.split("/").pop())).toEqual(["dd"]);
  });

  it("refetches a Chunk that arrives damaged", async () => {
    const { service, request, server } = setup();
    server.corrupt.add("bb");
    const outcome = await service.sync(request(), undefined, () => {});
    expect(outcome.status).toBe("synced");
    const hits = service.search({ key: alice, database: "home", query: "", order: "ranked", now: 1, zone: null }).hits;
    expect(hits).toHaveLength(3);
  });

  it("repairs a stored Chunk that was cut short by a killed tab instead of trusting it", async () => {
    const { service, request, root, server } = setup();
    await service.sync(request(), undefined, () => {});
    // A Chunk file that is a prefix of its content, as a tab killed mid-write leaves it.
    const chunks = tree(root).filter((f) => f.includes("/chunks/"));
    const torn = chunks[0]!;
    let dir: any = root;
    const parts = torn.split("/");
    for (const part of parts.slice(0, -1)) dir = dir.children.get(part);
    const file = dir.children.get(parts.at(-1)!);
    file.data = file.data.slice(0, 3);
    server.list = ["aa", "bb", "cc", "dd"];
    server.etag = '"v2"';
    const outcome = await service.sync(request(), undefined, () => {});
    expect(outcome).toMatchObject({ status: "synced" });
    const fresh = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: server.fetch, now: () => 5_000_000, busy: () => {} });
    expect(await fresh.restore({ key: alice, base: BASE, database: "home" })).toMatchObject({ status: "restored" });
  });

  it("reports failures by kind and leaves the old index searchable", async () => {
    const { service, request, server } = setup();
    await service.sync(request(), undefined, () => {});
    server.listStatus = 500;
    server.etag = '"v9"';
    expect(await service.sync(request(), undefined, () => {})).toMatchObject({ status: "failed", kind: "network" });
    expect(service.search({ key: alice, database: "home", query: "a", order: "ranked", now: 1, zone: null }).hits).toHaveLength(1);
  });

  it("creates nothing when the Server refuses the list (a signed-out session)", async () => {
    const { service, request, server, root } = setup();
    server.listStatus = 403;
    expect(await service.sync(request(), undefined, () => {})).toMatchObject({ status: "failed", kind: "access-withdrawn" });
    expect(tree(root)).toEqual([]);
  });

  it("cancels: the outcome says so, no state is saved, the Chunks fetched so far are kept", async () => {
    const { service, request, server, root } = setup();
    const controller = new AbortController();
    let seen = 0;
    server.gate = async (url) => {
      if (url.includes("/chunks/") && ++seen === 2) controller.abort();
    };
    const outcome = await service.sync(request(), controller.signal, () => {});
    expect(outcome).toEqual({ status: "cancelled" });
    expect(tree(root).some((f) => f.includes("/state."))).toBe(false);
    expect(anyOpenHandle(root)).toBe(false);
    expect(service.isLoaded(alice, "home")).toBe(false);
  });
});

describe("restoring at start-up", () => {
  it("loads the saved index again without the network and reports its age", async () => {
    const { service, request, root, server } = setup();
    await service.sync(request(), undefined, () => {});
    const later = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: (async () => { throw new Error("no network"); }) as never, now: () => 9_000_000, busy: () => {} });
    expect(await later.restore({ key: alice, base: BASE, database: "home" })).toEqual({ status: "restored", lastSynced: 1000, storedBytes: 24 });
    expect(later.search({ key: alice, database: "home", query: "c", order: "ranked", now: 1, zone: null }).hits).toEqual([{ path: "/cc" }]);
    expect(server.requests.length).toBeGreaterThan(0);
  });

  it("says nothing was stored for a Database never synced", async () => {
    const { service } = setup();
    expect(await service.restore({ key: alice, base: BASE, database: "home" })).toEqual({ status: "none" });
  });

  it("says evicted when Chunks of the saved state are gone, and cleans up", async () => {
    const { service, request, root } = setup();
    await service.sync(request(), undefined, () => {});
    const files = tree(root).filter((f) => f.includes("/chunks/"));
    let dir: any = root;
    const parts = files[0]!.split("/");
    for (const part of parts.slice(0, -1)) dir = dir.children.get(part);
    dir.children.delete(parts.at(-1)!);
    const fresh = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: fakeServer([]).fetch, now: () => 1, busy: () => {} });
    expect(await fresh.restore({ key: alice, base: BASE, database: "home" })).toEqual({ status: "evicted" });
    expect(tree(root)).toEqual([]);
    expect(fresh.isLoaded(alice, "home")).toBe(false);
  });

  it("says damaged, not evicted, when the Chunks are there but the saved state does not match them, and deletes it", async () => {
    const { service, request, root } = setup();
    await service.sync(request(), undefined, () => {});
    const stateFile = nodeAt(root, tree(root).find((f) => /\/state\.\d+$/.test(f))!) as any;
    stateFile.data = new TextEncoder().encode(new TextDecoder().decode(stateFile.data).replace(INDEX_VERSION, "3145560900900142000"));
    const fresh = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: fakeServer([]).fetch, now: () => 1, busy: () => {} });
    expect(await fresh.restore({ key: alice, base: BASE, database: "home" })).toEqual({ status: "damaged" });
    expect(tree(root)).toEqual([]);
    expect(fresh.isLoaded(alice, "home")).toBe(false);
  });

  it("says damaged when state files exist but none is whole, and deletes them", async () => {
    const { service, request, root } = setup();
    await service.sync(request(), undefined, () => {});
    const stateFile = nodeAt(root, tree(root).find((f) => /\/state\.\d+$/.test(f))!) as any;
    stateFile.data = stateFile.data.slice(0, 10);
    const fresh = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: fakeServer([]).fetch, now: () => 1, busy: () => {} });
    expect(await fresh.restore({ key: alice, base: BASE, database: "home" })).toEqual({ status: "damaged" });
    expect(tree(root)).toEqual([]);
  });

  it("a sync that deletes a damaged copy another tab replaced, then fails, says the copy is gone", async () => {
    const { service, request, root, server } = setup();
    await service.sync(request(), undefined, () => {});
    const stateFile = nodeAt(root, tree(root).find((f) => /\/state\.\d+$/.test(f))!) as any;
    // Another tab stored a different (here: damaged) state since this one loaded its own.
    stateFile.data = new TextEncoder().encode(new TextDecoder().decode(stateFile.data).replace(INDEX_VERSION, "3145560900900142000").replace('\\"v1\\"', '\\"v2\\"'));
    server.listStatus = 500;
    const outcome = await service.sync(request(), undefined, () => {});
    expect(outcome).toMatchObject({ status: "failed", lost: "damaged" });
    expect(tree(root)).toEqual([]);
  });

  it("falls back to the previous state when the newest was cut short", async () => {
    const { service, request, root } = setup();
    await service.sync(request(), undefined, () => {});
    const state = tree(root).find((f) => /\/state\.1$/.test(f))!;
    let dir: any = root;
    const parts = state.split("/");
    for (const part of parts.slice(0, -1)) dir = dir.children.get(part);
    const good = dir.children.get("state.1");
    const torn = dir.children.set("state.2", Object.assign(Object.create(Object.getPrototypeOf(good)), good, { name: "state.2", data: good.data.slice(0, 10), handleOpen: false })).get("state.2");
    expect(torn.data.length).toBe(10);
    const fresh = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: fakeServer([]).fetch, now: () => 1, busy: () => {} });
    expect(await fresh.restore({ key: alice, base: BASE, database: "home" })).toMatchObject({ status: "restored", lastSynced: 1000 });
  });
});

describe("deleting", () => {
  it("discarding a Database deletes its Chunks and state and forgets the index, others stay", async () => {
    const { service, request, root } = setup();
    await service.sync(request(), undefined, () => {});
    await service.sync(request(alice, "work"), undefined, () => {});
    await service.discard({ key: alice, database: "home" });
    expect(service.isLoaded(alice, "home")).toBe(false);
    expect(await service.stored({ key: alice, database: "home" })).toBe(0);
    expect(await service.stored({ key: alice, database: "work" })).toBe(24);
    expect(await service.restore({ key: alice, base: BASE, database: "home" })).toEqual({ status: "none" });
    expect(tree(root).length).toBeGreaterThan(0);
  });

  it("wiping deletes all of the User's data and leaves other Users alone", async () => {
    const { service, request, root, posted, server } = setup();
    await service.sync(request(), undefined, () => {});
    await service.sync(request(alice, "work"), undefined, () => {});
    server.user = "bob";
    await service.sync(request(bob), undefined, () => {});
    await service.wipe(alice);
    expect(posted).toEqual([alice, { ...alice, removedAt: expect.any(Number) }]);
    expect(service.isLoaded(alice, "home")).toBe(false);
    expect(await service.stored({ key: alice, database: "home" })).toBe(0);
    expect(await service.stored({ key: bob, database: "home" })).toBe(24);
    const bobDir = await nameOf(bob.user);
    expect(tree(root).every((f) => f.includes(`/${bobDir}/`))).toBe(true);
  });

  it("wiping during a sync stops it and nothing is re-created", async () => {
    const { service, request, root, server } = setup();
    let release!: () => void;
    const held = new Promise<void>((r) => (release = r));
    let reached!: () => void;
    const atChunk = new Promise<void>((r) => (reached = r));
    server.gate = async (url) => {
      if (url.includes("/chunks/")) {
        reached();
        await held;
      }
    };
    const syncing = service.sync(request(), undefined, () => {});
    await atChunk;
    const wiping = service.wipe(alice);
    release();
    expect(await syncing).toEqual({ status: "cancelled" });
    await wiping;
    expect(tree(root)).toEqual([]);
    expect(service.isLoaded(alice, "home")).toBe(false);
  });

  it("a sync queued behind a wipe never starts: it is cancelled before it asks the Server for anything", async () => {
    const { service, request, root, server } = setup();
    // something else holds the User's data, so the sync has to queue
    const locks = processLocks();
    const lock = await userLockName(alice);
    let release!: () => void;
    const holding = new Promise<void>((r) => (release = r));
    const busy = locks.request(lock, "exclusive", undefined, () => holding);
    const queued = new SyncService({ api: fakeApi(), root: root as never, locks, fetch: server.fetch, now: () => 1, busy: () => {} });
    const syncing = queued.sync(request(), undefined, () => {});
    const wiping = queued.wipe(alice);
    release();
    await busy;
    expect(await syncing).toEqual({ status: "cancelled" });
    await wiping;
    expect(server.requests).toEqual([]);
    expect(tree(root)).toEqual([]);
  });

  it("a wipe in another tab (the channel) stops the sync here and drops the loaded index", async () => {
    const { service, request, channelListeners } = setup();
    await service.sync(request(), undefined, () => {});
    expect(service.isLoaded(alice, "home")).toBe(true);
    channelListeners[0]!(alice);
    expect(service.isLoaded(alice, "home")).toBe(false);
    expect(() => service.search({ key: alice, database: "home", query: "a", order: "ranked", now: 1, zone: null })).toThrow();
  });
});

describe("wiping from the page", () => {
  it("deletes a User's data without a Worker, announcing it first, and is fine when there is nothing", async () => {
    const { service, request, root, server } = setup();
    await service.sync(request(), undefined, () => {});
    server.user = "bob";
    await service.sync(request(bob), undefined, () => {});
    const told: unknown[] = [];
    const deps = { root: root as never, locks: processLocks(), now: () => 7, announce: (k: unknown, at?: number) => void told.push([k, at]) };
    await wipeUserData(deps, alice);
    // before the removal (stops what runs), and again after it, inside the lock (drops what was loaded meanwhile)
    expect(told).toEqual([
      [alice, undefined],
      [alice, 7],
    ]);
    expect(await service.stored({ key: alice, database: "home" })).toBe(0);
    expect(await service.stored({ key: bob, database: "home" })).toBe(24);
    await wipeUserData(deps, alice); // again: nothing there
    await wipeUserData({ ...deps, root: newRoot() as never }, alice);
  });
});

describe("locks", () => {
  it("a shared holder lets another shared one in and makes an exclusive one wait", async () => {
    const locks = processLocks();
    const order: string[] = [];
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    const a = locks.request("n", "shared", undefined, async () => (order.push("a"), await gate, order.push("a-end")));
    const b = locks.request("n", "shared", undefined, async () => void order.push("b"));
    const c = locks.request("n", "exclusive", undefined, async () => void order.push("c"));
    await b;
    expect(order).toEqual(["a", "b"]);
    release();
    await Promise.all([a, c]);
    expect(order).toEqual(["a", "b", "a-end", "c"]);
  });

  it("a waiting request is dropped when its signal aborts", async () => {
    const locks = processLocks();
    let release!: () => void;
    const first = locks.request("n", "exclusive", undefined, () => new Promise<void>((r) => (release = r)));
    const controller = new AbortController();
    const second = locks.request("n", "exclusive", controller.signal, async () => "ran");
    controller.abort();
    await expect(second).rejects.toMatchObject({ name: "AbortError" });
    release();
    await first;
  });
});


const query = (key = alice, q = "") => ({ key, database: "home", query: q, order: "ranked", now: 1, zone: null });

/** Two tabs: separate engines (each Worker has its own), one OPFS and one set of locks. */
function twoTabs(list = ["aa", "bb"]) {
  const root = newRoot(() => 1_000_000);
  const locks = processLocks();
  const server = fakeServer(list);
  const make = (now: number) => new SyncService({ api: fakeApi(), root: root as never, locks, fetch: server.fetch, now: () => now, busy: () => {} });
  return { root, server, a: make(2_000_000), b: make(3_000_000) };
}

const request = (database = "home") => ({ key: alice, base: BASE, database, foldedNames: false });

describe("several tabs of one browser", () => {
  it("a tab holding an older index loads the one another tab stored before it says up to date", async () => {
    const { a, b, server } = twoTabs();
    await a.sync(request(), undefined, () => {});
    expect(await b.restore({ key: alice, base: BASE, database: "home" })).toMatchObject({ status: "restored" });
    server.list = ["aa", "bb", "dd"];
    server.etag = '"v2"';
    expect(await a.sync(request(), undefined, () => {})).toMatchObject({ status: "synced" });
    // the Server now answers 304 to the stored state's ETag, but this tab's index is the old one
    expect(await b.sync(request(), undefined, () => {})).toMatchObject({ status: "up-to-date" });
    expect(b.search(query(alice, "dd")).hits).toEqual([{ path: "/dd" }]);
  });

  it("restoring in a tab whose index is older than the stored state loads the stored one", async () => {
    const { a, b, server } = twoTabs();
    await a.sync(request(), undefined, () => {});
    await b.restore({ key: alice, base: BASE, database: "home" });
    server.list = ["aa", "bb", "dd"];
    server.etag = '"v2"';
    await a.sync(request(), undefined, () => {});
    expect(await b.restore({ key: alice, base: BASE, database: "home" })).toMatchObject({ status: "restored" });
    expect(b.search(query(alice, "dd")).hits).toHaveLength(1);
  });

  it("a User dropped while the state is being written is not marked loaded", async () => {
    const listeners: ((m: { server: string; user: string }) => void)[] = [];
    const root = newRoot(() => 1, {
      onWrite: (file) => {
        if (file.name.startsWith("state.")) listeners[0]!(alice);
      },
    });
    const service = new SyncService({
      api: fakeApi(),
      root: root as never,
      locks: processLocks(),
      fetch: fakeServer(["aa"]).fetch,
      now: () => 1,
      channel: { post: () => {}, onMessage: (l) => listeners.push(l) },
      busy: () => {},
    });
    expect(await service.sync(request(), undefined, () => {})).toEqual({ status: "cancelled" });
    expect(service.isLoaded(alice, "home")).toBe(false);
  });

  it("a discard in one tab stops the sync and drops the index in the others", async () => {
    const { service, request: req, channelListeners, posted } = setup();
    await service.sync(req(), undefined, () => {});
    await service.discard({ key: alice, database: "home" });
    expect(posted).toContainEqual({ server: alice.server, user: alice.user, database: "home" });
    const other = setup();
    await other.service.sync(other.request(), undefined, () => {});
    await other.service.sync(other.request(alice, "work"), undefined, () => {});
    channelListeners.length = 0;
    other.channelListeners[0]!({ server: alice.server, user: alice.user, database: "home" });
    expect(other.service.isLoaded(alice, "home")).toBe(false);
    expect(other.service.isLoaded(alice, "work")).toBe(true);
  });
});

describe("what the Server says about the list", () => {
  it.each([403, 404])("a %i for the list deletes the Synced index, as the native client does", async (status) => {
    const { service, request: req, server, root } = setup();
    await service.sync(req(), undefined, () => {});
    server.listStatus = status;
    server.etag = '"v2"';
    expect(await service.sync(req(), undefined, () => {})).toMatchObject({ status: "failed", kind: "access-withdrawn" });
    expect(service.isLoaded(alice, "home")).toBe(false);
    expect(await service.stored({ key: alice, database: "home" })).toBe(0);
    expect(tree(root).filter((f) => f.includes("/chunks/") || f.includes("/state."))).toEqual([]);
    expect(() => service.search(query())).toThrow();
  });

  it("a 404 for a Chunk is not a withdrawal: the stored index stays", async () => {
    const { service, request: req, server } = setup();
    await service.sync(req(), undefined, () => {});
    server.list = ["aa", "bb", "cc", "dd"];
    server.etag = '"v2"';
    server.chunkStatus = 404;
    expect(await service.sync(req(), undefined, () => {})).toMatchObject({ status: "failed", kind: "version-gone" });
    expect(await service.stored({ key: alice, database: "home" })).toBe(24);
    expect(service.search(query()).hits).toHaveLength(3);
  });

  it("other failures keep the stored index (a 401 on the list is the network's)", async () => {
    const { service, request: req, server } = setup();
    await service.sync(req(), undefined, () => {});
    server.listStatus = 401;
    expect(await service.sync(req(), undefined, () => {})).toMatchObject({ status: "failed", kind: "network" });
    expect(service.search(query()).hits).toHaveLength(3);
  });
});

describe("what is asked of the browser's cache", () => {
  it("never reads or stores the list, the Chunks or the identity in the HTTP cache", async () => {
    const { service, request: req, server } = setup();
    await service.sync(req(), undefined, () => {});
    expect(server.requests.length).toBeGreaterThan(3);
    expect(server.requests.filter((r) => r.cache !== "no-store")).toEqual([]);
  });
});

describe("a Chunk that stays damaged", () => {
  it("is fetched as often as the core allows and then fails the sync as corrupt", async () => {
    const { service, request: req, server } = setup();
    server.alwaysCorrupt.add("bb");
    expect(await service.sync(req(), undefined, () => {})).toMatchObject({ status: "failed", kind: "corrupt-chunk" });
    expect(server.requests.filter((r) => r.url.endsWith("/chunks/bb"))).toHaveLength(3);
    expect(service.isLoaded(alice, "home")).toBe(false);
  });
});

describe("a full disk", () => {
  it("is reported as quota, not as a store failure", async () => {
    const root = newRoot(() => 1, {
      onWrite: (file) => {
        if (!file.name.startsWith("state.")) throw new DomError("QuotaExceededError");
      },
    });
    const service = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: fakeServer(["aa"]).fetch, now: () => 1, busy: () => {} });
    expect(await service.sync(request(), undefined, () => {})).toMatchObject({ status: "failed", kind: "quota" });
    expect(anyOpenHandle(root)).toBe(false);
  });
});

describe("an interrupted first sync", () => {
  it("is not an index, but its Chunks stay for the next sync; discard and wipe still delete them", async () => {
    const controller = new AbortController();
    let written = 0;
    const root = newRoot(() => 1, {
      onWrite: (file) => {
        if (!file.name.startsWith("state.") && ++written === 2) controller.abort();
      },
    });
    const server = fakeServer(["aa", "bb", "cc"]);
    const service = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: server.fetch, now: () => 1, busy: () => {} });
    expect(await service.sync(request(), controller.signal, () => {})).toEqual({ status: "cancelled" });
    const kept = tree(root).filter((f) => f.includes("/chunks/")).length;
    expect(kept).toBeGreaterThan(0);
    const fresh = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: server.fetch, now: () => 1, busy: () => {} });
    expect(await fresh.restore({ key: alice, base: BASE, database: "home" })).toEqual({ status: "none" });
    expect(tree(root).filter((f) => f.includes("/chunks/")).length).toBe(kept);
    const before = server.requests.length;
    await fresh.sync(request(), undefined, () => {});
    expect(server.requests.slice(before).filter((r) => r.url.includes("/chunks/")).length).toBe(3 - kept);
    await fresh.discard({ key: alice, database: "home" });
    expect(tree(root)).toEqual([]);
  });
});

describe("another person signed in meanwhile", () => {
  it("nothing is stored when the list was fetched as someone else", async () => {
    const { service, request: req, server, root } = setup();
    server.user = "mallory";
    expect(await service.sync(req(), undefined, () => {})).toMatchObject({ status: "failed", kind: "other-user" });
    expect(tree(root)).toEqual([]);
    expect(server.requests.some((r) => r.url.includes("/chunks/"))).toBe(false);
  });

  it("a User who changed during the sync leaves no state and no new Chunks", async () => {
    const { service, request: req, server, root } = setup();
    server.gate = async (url) => {
      if (url.includes("/chunks/")) server.user = "bob";
    };
    expect(await service.sync(req(), undefined, () => {})).toMatchObject({ status: "failed", kind: "other-user" });
    expect(tree(root)).toEqual([]);
    expect(service.isLoaded(alice, "home")).toBe(false);
  });

  it("with an older index stored, that stays loaded and only the new Chunks go", async () => {
    const { service, request: req, server, root } = setup();
    await service.sync(req(), undefined, () => {});
    const before = tree(root);
    server.list = ["aa", "bb", "cc", "dd"];
    server.etag = '"v2"';
    server.gate = async (url) => {
      if (url.includes("/chunks/")) server.user = "bob";
    };
    expect(await service.sync(req(), undefined, () => {})).toMatchObject({ status: "failed", kind: "other-user" });
    expect(tree(root)).toEqual(before);
    expect(service.search(query()).hits).toHaveLength(3);
    expect(service.search(query(alice, "dd")).hits).toHaveLength(0);
  });
});

describe("a state written by a newer build", () => {
  async function newer(root: ReturnType<typeof newRoot>) {
    const state = tree(root).find((f) => /\/state\.1$/.test(f))!;
    const file = nodeAt(root, state) as { data: Uint8Array };
    const parsed = JSON.parse(new TextDecoder().decode(file.data));
    parsed.format = 99;
    file.data = new TextEncoder().encode(JSON.stringify(parsed));
    return state;
  }

  it("is left alone by restore, which reports it", async () => {
    const { service, request: req, root } = setup();
    await service.sync(req(), undefined, () => {});
    const state = await newer(root);
    const before = tree(root);
    const fresh = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: fakeServer([]).fetch, now: () => 1, busy: () => {} });
    expect(await fresh.restore({ key: alice, base: BASE, database: "home" })).toEqual({ status: "newer-build" });
    expect(tree(root)).toEqual(before);
    expect(state).toBeTruthy();
  });

  it("is left alone by a sync, which fails without asking the Server", async () => {
    const { service, request: req, root, server } = setup();
    await service.sync(req(), undefined, () => {});
    await newer(root);
    const before = tree(root);
    const fresh = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: server.fetch, now: () => 1, busy: () => {} });
    const asked = server.requests.length;
    expect(await fresh.sync(req(), undefined, () => {})).toMatchObject({ status: "failed", kind: "newer-build" });
    expect(tree(root)).toEqual(before);
    expect(server.requests.length).toBe(asked);
  });
});

describe("discarding when the engine fails", () => {
  it("still deletes the files", async () => {
    const api = fakeApi();
    const root = newRoot();
    const server = fakeServer(["aa"]);
    const service = new SyncService({ api, root: root as never, locks: processLocks(), fetch: server.fetch, now: () => 1, busy: () => {} });
    await service.sync(request(), undefined, () => {});
    api.engine.forget = () => {
      throw new Error("unreachable");
    };
    await service.discard({ key: alice, database: "home" });
    expect(tree(root)).toEqual([]);
    expect(service.isLoaded(alice, "home")).toBe(false);
  });
});

describe("the Chunk store", () => {
  it("closes the handles it opened and removes the files it created when one cannot be opened", async () => {
    const root = newRoot();
    root.env.openFails.add("cc");
    const db = await root.getDirectoryHandle("d", { create: true });
    const backend = await ChunkBackend.open(db as never, true);
    await expect(backend.prepare(["aa", "bb", "cc", "dd"], true)).rejects.toBeDefined();
    expect(anyOpenHandle(root)).toBe(false);
    await backend.close();
    expect(tree(root)).toEqual([]);
  });

  it("removes a file it created for writing and never filled", async () => {
    const root = newRoot();
    const db = await root.getDirectoryHandle("d", { create: true });
    const backend = await ChunkBackend.open(db as never, true);
    await backend.prepare(["aa", "bb"], true);
    backend.put("aa", new TextEncoder().encode("chunk:aa"));
    await backend.close();
    expect(tree(root)).toEqual(["d/chunks/aa"]);
  });
});

describe("probing the storage when the Worker starts", () => {
  it("lets two Workers starting together both succeed, and leaves nothing behind", async () => {
    const root = newRoot(() => 1_000_000);
    await Promise.all([probeStorage(root as never, 1_000_000), probeStorage(root as never, 1_000_000)]);
    expect(tree(root)).toEqual([]);
  });

  it("removes a probe an earlier Worker left, but not a fresh one another Worker is using", async () => {
    let clock = 1_000_000;
    const root = newRoot(() => clock);
    await root.getFileHandle(".probe-old", { create: true });
    clock = 1_000_000 + 10 * 60_000;
    await root.getFileHandle(".probe-fresh", { create: true });
    await probeStorage(root as never, clock);
    expect(tree(root)).toEqual([".probe-fresh"]);
  });

  it("refuses when sync access handles cannot be opened, and still removes its file", async () => {
    const root = newRoot();
    root.env.openFails.add(".probe");
    await expect(probeStorage(root as never, 1)).rejects.toBeDefined();
    expect(tree(root)).toEqual([]);
  });
});


describe("deleting while the browser still holds the files", () => {
  afterEach(() => vi.useRealTimers());

  async function held() {
    const { service, request, root } = setup();
    await service.sync(request(), undefined, () => {});
    const chunk = tree(root).find((f) => f.includes("/chunks/"))!;
    const file = nodeAt(root, chunk) as { handleOpen: boolean };
    file.handleOpen = true; // a terminated Worker's handle, closed by the browser some time after its lock is free
    return { root, file, deps: { root: root as never, locks: processLocks(), now: () => 1, announce: () => {} } };
  }

  it("a wipe waits for the handles to close and then succeeds", async () => {
    vi.useFakeTimers();
    const { root, file, deps } = await held();
    let done = false;
    const wiping = wipeUserData(deps, alice).then(() => (done = true));
    await vi.advanceTimersByTimeAsync(500);
    expect(done).toBe(false);
    file.handleOpen = false;
    await vi.advanceTimersByTimeAsync(500);
    await wiping;
    expect(tree(root)).toEqual([]);
  });

  it("a discard waits the same way", async () => {
    vi.useFakeTimers();
    const { root, file, deps } = await held();
    const discarding = discardData(deps, alice, "home");
    await vi.advanceTimersByTimeAsync(300);
    file.handleOpen = false;
    await vi.advanceTimersByTimeAsync(300);
    await discarding;
    expect(tree(root)).toEqual([]);
  });

  it("gives up well inside the sign-out bound when the handles never close", async () => {
    vi.useFakeTimers();
    const { deps } = await held();
    const wiping = wipeUserData(deps, alice);
    const failed = expect(wiping).rejects.toMatchObject({ name: "NoModificationAllowedError" });
    await vi.advanceTimersByTimeAsync(4_000);
    await failed;
  });
});

describe("another tab deleting while this one loads", () => {
  it("a restore that a wipe overtakes while it loads leaves nothing loaded", async () => {
    const { a, root } = twoTabs();
    await a.sync(request(), undefined, () => {});
    const listeners: ((m: { server: string; user: string }) => void)[] = [];
    const api = fakeApi();
    const real = api.liveHashes;
    api.liveHashes = (state) => {
      listeners[0]!(alice); // the wipe is announced while the Chunks are being opened
      return real(state);
    };
    const late = new SyncService({ api, root: root as never, locks: processLocks(), fetch: fakeServer([]).fetch, now: () => 1, channel: { post: () => {}, onMessage: (l) => listeners.push(l) }, busy: () => {} });
    expect(await late.restore({ key: alice, base: BASE, database: "home" })).toEqual({ status: "cancelled" });
    expect(late.isLoaded(alice, "home")).toBe(false);
    expect(() => late.search(query())).toThrow();
  });

  it("a sync that a discard overtakes before it assembles stores and loads nothing", async () => {
    const listeners: ((m: { server: string; user: string; database?: string }) => void)[] = [];
    const api = fakeApi();
    const begin = api.engine.begin.bind(api.engine);
    api.engine.begin = (...args) => {
      const session = begin(...args);
      const live = session.live.bind(session);
      session.live = () => {
        listeners[0]!({ ...alice, database: "home" });
        return live();
      };
      return session;
    };
    const root = newRoot(() => 1);
    const service = new SyncService({ api, root: root as never, locks: processLocks(), fetch: fakeServer(["aa"]).fetch, now: () => 1, channel: { post: () => {}, onMessage: (l) => listeners.push(l) }, busy: () => {} });
    expect(await service.sync(request(), undefined, () => {})).toEqual({ status: "cancelled" });
    expect(service.isLoaded(alice, "home")).toBe(false);
    expect(tree(root).some((f) => f.includes("/state."))).toBe(false);
  });

  it("the announcement after the removal drops an index loaded before it, and spares one loaded after it", async () => {
    let clock = 1_000_000;
    const root = newRoot(() => clock);
    const server = fakeServer(["aa"]);
    const listeners: ((m: { server: string; user: string; database?: string; removedAt?: number }) => void)[] = [];
    const service = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: server.fetch, now: () => clock, channel: { post: () => {}, onMessage: (l) => listeners.push(l) }, busy: () => {} });
    await service.sync(request(), undefined, () => {});
    listeners[0]!({ ...alice, database: "home", removedAt: clock + 10 }); // removed after this tab loaded
    expect(service.isLoaded(alice, "home")).toBe(false);
    clock += 100;
    await service.sync(request(), undefined, () => {}); // a legitimate later sync
    listeners[0]!({ ...alice, database: "home", removedAt: clock - 50 }); // a late message about an older removal
    expect(service.isLoaded(alice, "home")).toBe(true);
    listeners[0]!({ ...alice, removedAt: clock + 10 }); // the whole User
    expect(service.isLoaded(alice, "home")).toBe(false);
  });

  it("a search says the index was removed when an announcement took it, and no-index when nothing did", async () => {
    const { service, request: req, channelListeners } = setup();
    expect(() => service.search(query())).toThrow(expect.objectContaining({ kind: "no-index" }));
    await service.sync(req(), undefined, () => {});
    channelListeners[0]!({ ...alice, database: "home" });
    expect(() => service.search(query())).toThrow(expect.objectContaining({ kind: "index-removed" }));
    await service.sync(req(), undefined, () => {});
    expect(service.search(query()).hits.length).toBeGreaterThan(0);
  });
});

describe("a withdrawal is checked and announced", () => {
  it("deletes only when the Server still sees this User: with another User's session nothing is deleted", async () => {
    const { service, request: req, server } = setup();
    await service.sync(req(), undefined, () => {});
    server.listStatus = 404;
    server.etag = '"v2"';
    server.user = "bob";
    expect(await service.sync(req(), undefined, () => {})).toMatchObject({ status: "failed", kind: "other-user" });
    expect(await service.stored({ key: alice, database: "home" })).toBe(24);
    expect(service.search(query()).hits).toHaveLength(3);
  });

  it("deletes nothing when a proxy answers 404 to everything, the identity check included", async () => {
    const { service, request: req, server } = setup();
    await service.sync(req(), undefined, () => {});
    server.forceStatus = 404;
    expect(await service.sync(req(), undefined, () => {})).toMatchObject({ status: "failed", kind: "network" });
    expect(await service.stored({ key: alice, database: "home" })).toBe(24);
    expect(service.search(query()).hits).toHaveLength(3);
  });

  it("a search while the withdrawal's removal is still running says the index was removed, not evicted", async () => {
    const { service, request: req, server, root } = setup();
    await service.sync(req(), undefined, () => {});
    server.listStatus = 403;
    server.etag = '"v2"';
    let release!: () => void;
    const held = new Promise<void>((r) => (release = r));
    let reached!: () => void;
    const atRemoval = new Promise<void>((r) => (reached = r));
    const proto = Object.getPrototypeOf(root) as { removeEntry: (...a: unknown[]) => Promise<void> };
    const real = proto.removeEntry;
    proto.removeEntry = async function (this: unknown, ...a: unknown[]) {
      reached();
      await held;
      return real.apply(this, a);
    };
    try {
      const syncing = service.sync(req(), undefined, () => {});
      await atRemoval;
      expect(() => service.search(query())).toThrow(expect.objectContaining({ kind: "index-removed" }));
      release();
      expect(await syncing).toMatchObject({ status: "failed", kind: "access-withdrawn" });
    } finally {
      proto.removeEntry = real;
    }
  });

  it("tells the other tabs once the files are gone", async () => {
    const { service, request: req, server, posted } = setup();
    await service.sync(req(), undefined, () => {});
    server.listStatus = 403;
    server.etag = '"v2"';
    await service.sync(req(), undefined, () => {});
    const told = posted.filter((m) => m.removedAt !== undefined);
    expect(told).toEqual([{ ...alice, database: "home", removedAt: expect.any(Number) }]);
  });
});

describe("a session that ended is not another person's", () => {
  it.each([
    ["no session (401)", null],
    ["the Guest", "guest"],
  ])("%s fails the sync as signed out and keeps what it fetched", async (_name, who) => {
    const { service, request: req, server, root } = setup();
    server.gate = async (url) => {
      if (url.includes("/chunks/")) server.user = who as never;
    };
    expect(await service.sync(req(), undefined, () => {})).toMatchObject({ status: "failed", kind: "signed-out" });
    expect(tree(root).filter((f) => f.includes("/chunks/")).length).toBeGreaterThan(0);
  });
});

describe("discarding", () => {
  it("is never cancelled by another discard of the same Database", async () => {
    const { service, root } = setup();
    const first = service.discard({ key: alice, database: "home" });
    const second = service.discard({ key: alice, database: "home" });
    await expect(Promise.all([first, second])).resolves.toBeDefined();
    expect(tree(root)).toEqual([]);
  });

  it("waits for a sync's lock instead of being aborted by a second discard", async () => {
    const root = newRoot();
    const locks = processLocks();
    const service = new SyncService({ api: fakeApi(), root: root as never, locks, fetch: fakeServer(["aa"]).fetch, now: () => 1, busy: () => {} });
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    const holding = locks.request(await databaseLockName(alice, "home"), "exclusive", undefined, () => gate);
    const first = service.discard({ key: alice, database: "home" });
    const second = service.discard({ key: alice, database: "home" });
    release();
    await holding;
    await expect(first).resolves.toBeUndefined();
    await expect(second).resolves.toBeUndefined();
  });

  it("announces itself before and, inside the lock, after the removal", async () => {
    const { root } = setup();
    const told: unknown[] = [];
    await discardData({ root: root as never, locks: processLocks(), now: () => 9, announce: (k, db, at) => void told.push([k, db, at]) }, alice, "home");
    expect(told).toEqual([
      [alice, "home", undefined],
      [alice, "home", 9],
    ]);
  });
});
