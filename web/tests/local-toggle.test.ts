import { describe, expect, it } from "vitest";
import { LocalSearch, type LocalDeps } from "../src/lib/local/controller";
import { fetchExportSize, fetchCurrentUser } from "../src/lib/local/export-size";
import { SearchLocallyStore } from "../src/lib/local/enabled";
import type { ModelEvent } from "../src/lib/types";

const BASE = "https://nas.example/app/";
const key = { server: "https://nas.example/app", user: "alice" };

function memory() {
  const data = new Map<string, string>();
  return { data, getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => void data.set(k, v), removeItem: (k: string) => void data.delete(k) };
}

describe("what the browser keeps of the search-locally toggles", () => {
  it("is kept per Server origin and User, so two of them never see each other's", () => {
    const store = memory();
    new SearchLocallyStore(store, key).apply(["home"], []);
    expect(new SearchLocallyStore(store, key).load()).toEqual(["home"]);
    expect(new SearchLocallyStore(store, { ...key, user: "bob" }).load()).toEqual([]);
    expect(new SearchLocallyStore(store, { ...key, server: "https://other.example" }).load()).toEqual([]);
    // names with the separators of a naive key cannot collide
    new SearchLocallyStore(store, { server: "a:b", user: "c" }).apply(["x"], []);
    expect(new SearchLocallyStore(store, { server: "a", user: "b:c" }).load()).toEqual([]);
  });

  it("clear removes the entry, and unreadable or blocked storage reads as nothing", () => {
    const store = memory();
    const s = new SearchLocallyStore(store, key);
    s.apply(["home"], []);
    s.clear();
    expect(store.data.size).toBe(0);
    expect(s.load()).toEqual([]);
    store.setItem([...store.data.keys()][0] ?? "locate64:search-locally:" + JSON.stringify([key.server, key.user]), "not json");
    expect(s.load()).toEqual([]);
    const blocked = new SearchLocallyStore({ getItem: () => { throw new Error("blocked"); }, setItem: () => { throw new Error("blocked"); }, removeItem: () => { throw new Error("blocked"); } }, key);
    expect(blocked.load()).toEqual([]);
    expect(() => { blocked.apply(["a"], []); blocked.clear(); }).not.toThrow();
  });
});

describe("applying a difference to what is kept", () => {
  it("adds and removes only what it is told, from what the entry holds now", () => {
    const store = memory();
    const a = new SearchLocallyStore(store, key);
    const b = new SearchLocallyStore(store, key);
    a.apply(["home"], []);
    b.apply(["work"], []);
    expect(a.load().sort()).toEqual(["home", "work"]);
    a.apply([], ["home"]);
    expect(b.load()).toEqual(["work"]);
    b.apply([], ["work"]);
    expect(store.data.size).toBe(0);
  });
});

describe("the Export size of a Database", () => {
  const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

  it("comes from the Databases list", async () => {
    const urls: string[] = [];
    const size = await fetchExportSize(async (u) => (urls.push(String(u)), json([{ name: "other", export_size: 1 }, { name: "home", export_size: 2048 }])), BASE, "home");
    expect(size).toBe(2048);
    expect(urls).toEqual(["https://nas.example/app/api/v1/databases"]);
  });

  it("asks the Server for the Export itself when the list does not know its size yet", async () => {
    const urls: string[] = [];
    const size = await fetchExportSize(
      async (u) => (urls.push(String(u)), String(u).endsWith("/export") ? json({ export_size: 777 }) : json([{ name: "ho me", export_size: null }])),
      BASE,
      "ho me",
    );
    expect(size).toBe(777);
    expect(urls.at(-1)).toBe("https://nas.example/app/api/v1/databases/ho%20me/export");
  });

  it("is null when the Server cannot say", async () => {
    expect(await fetchExportSize(async () => json({}, 500), BASE, "home")).toBeNull();
    expect(await fetchExportSize(async () => { throw new Error("offline"); }, BASE, "home")).toBeNull();
    expect(await fetchExportSize(async (u) => (String(u).endsWith("/export") ? json({}, 403) : json([{ name: "home" }])), BASE, "home")).toBeNull();
    expect(await fetchExportSize(async () => json([{ name: "gone", export_size: 1 }]), BASE, "home")).toBeNull();
  });
});

describe("who the Server says is signed in", () => {
  const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
  it("is the username, null for the Guest, and an error when the Server cannot say", async () => {
    const urls: string[] = [];
    expect(await fetchCurrentUser(async (u) => (urls.push(String(u)), json({ username: "alice" })), BASE)).toBe("alice");
    expect(urls).toEqual(["https://nas.example/app/api/v1/user"]);
    expect(await fetchCurrentUser(async () => json({ guest: true }), BASE)).toBeNull();
    await expect(fetchCurrentUser(async () => json({}, 401), BASE)).rejects.toThrow();
    await expect(fetchCurrentUser(async () => { throw new Error("offline"); }, BASE)).rejects.toThrow();
  });
});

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

function setup(over: Partial<LocalDeps> = {}, client = stubClient(), initial: string[] = [], store = memory()) {
  const events: ModelEvent[] = [];
  const kept = new SearchLocallyStore(store, key);
  if (initial.length > 0) kept.apply(initial, []);
  const local = new LocalSearch({
    client,
    wipeDirect: async () => {},
    discardDirect: async () => {},
    key,
    base: BASE,
    send: (e) => events.push(e),
    now: () => 5_000_000,
    timeZone: null,
    exportSize: async () => 1000,
    enabled: kept,
    ...over,
  });
  return { local, events, kept, store };
}

const deferred = <T>() => {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
};

describe("LocalSearch: the confirmation's lookup", () => {
  it("answers LookUpExportSize with the size and what the browser already stores", async () => {
    const { local, events } = setup({}, stubClient({ stored: async () => 300 }));
    local.handle({ LookUpExportSize: { source: "home" } });
    await waitUntil(() => events.length > 0);
    expect(events).toEqual([{ ExportSizeReceived: { source: "home", bytes: 1000, stored_bytes: 300 } }]);
  });

  it("says nothing is stored as no number", async () => {
    const { local, events } = setup();
    local.handle({ LookUpExportSize: { source: "home" } });
    await waitUntil(() => events.length > 0);
    expect(events).toEqual([{ ExportSizeReceived: { source: "home", bytes: 1000, stored_bytes: null } }]);
  });

  it("answers a size that cannot be had with ExportSizeFailed, and never starts the Worker for it", async () => {
    let asked = false;
    const { local, events } = setup({ exportSize: async () => null }, stubClient({ stored: async () => ((asked = true), 5) }));
    local.handle({ LookUpExportSize: { source: "home" } });
    await waitUntil(() => events.length > 0);
    expect(events).toEqual([{ ExportSizeFailed: { source: "home" } }]);
    expect(asked).toBe(false);
  });

  it("without a way to look it up, the confirmation is marked failed", async () => {
    const { local, events } = setup({ exportSize: undefined });
    local.handle({ LookUpExportSize: { source: "home" } });
    await waitUntil(() => events.length > 0);
    expect(events).toEqual([{ ExportSizeFailed: { source: "home" } }]);
  });
});

describe("LocalSearch: the Settings list's storage figures", () => {
  it("answers EstimateStorage with the browser's estimate, each Export size and the bytes stored of the searched ones", async () => {
    const asked: string[] = [];
    const { local, events } = setup(
      { estimate: async () => ({ usage: 40, quota: 1000 }), exportSizes: async () => new Map([["home", 500]]) },
      stubClient({ stored: async (r: { database: string }) => (asked.push(r.database), 40) }),
      ["home"],
    );
    local.handle({ PersistSearchLocally: { sources: ["home"] } });
    local.handle({ EstimateStorage: { sources: ["home", "work"] } });
    await waitUntil(() => events.length > 0);
    expect(events).toEqual([
      {
        StorageEstimated: {
          usage: 40,
          quota: 1000,
          databases: [
            { source: "home", export_size: 500, stored_bytes: 40 },
            { source: "work", export_size: null, stored_bytes: null },
          ],
        },
      },
    ]);
    // the Worker is asked only about the one that is searched locally
    expect(asked).toEqual(["home"]);
  });

  it("reads the Databases list once for all sources, and never asks the Server to build an Export", async () => {
    const urls: string[] = [];
    const json = (b: unknown) => new Response(JSON.stringify(b));
    const { fetchExportSizes } = await import("../src/lib/local/export-size");
    const { local, events } = setup({
      estimate: async () => ({ usage: 1, quota: 2 }),
      exportSizes: () => fetchExportSizes(async (u) => (urls.push(String(u)), json([{ name: "a", export_size: 5 }, { name: "b", export_size: null }, { name: "c", export_size: 7 }])), BASE),
    });
    local.handle({ EstimateStorage: { sources: ["a", "b", "c"] } });
    await waitUntil(() => events.length > 0);
    expect(urls).toEqual(["https://nas.example/app/api/v1/databases"]);
    expect((events[0] as any).StorageEstimated.databases.map((d: any) => d.export_size)).toEqual([5, null, 7]);
  });

  it("reports an estimate the browser cannot give as unknown", async () => {
    const { local, events } = setup({ estimate: async () => { throw new Error("no"); } });
    local.handle({ EstimateStorage: { sources: [] } });
    await waitUntil(() => events.length > 0);
    expect(events).toEqual([{ StorageEstimated: { usage: null, quota: null, databases: [] } }]);
  });

  it("without an estimate function the figures are unknown", async () => {
    const { local, events } = setup();
    local.handle({ EstimateStorage: { sources: [] } });
    await waitUntil(() => events.length > 0);
    expect(events).toEqual([{ StorageEstimated: { usage: null, quota: null, databases: [] } }]);
  });

  it("reads the estimate only after a running deletion has finished, so the usage is not stale", async () => {
    const late = deferred<null>();
    let used = 900;
    const { local, events } = setup(
      { estimate: async () => ({ usage: used, quota: 1000 }) },
      stubClient({ discard: async () => { await late.promise; used = 10; return null; } }),
    );
    local.handle({ DiscardSyncedIndex: { source: "home" } });
    local.handle({ EstimateStorage: { sources: ["home"] } });
    await new Promise((r) => setTimeout(r, 20));
    const estimated = () => events.filter((e) => "StorageEstimated" in (e as object));
    expect(estimated()).toEqual([]);
    late.resolve(null);
    await waitUntil(() => estimated().length > 0);
    expect((estimated()[0] as any).StorageEstimated.usage).toBe(10);
  });

  it("does not wait for a stuck deletion for ever, and reads again once it has ended", async () => {
    const late = deferred<null>();
    let used = 900;
    const { local, events } = setup(
      { estimate: async () => ({ usage: used, quota: 1000 }), storedTimeoutMs: 30 },
      stubClient({ discard: async () => { await late.promise; used = 10; return null; } }),
    );
    local.handle({ DiscardSyncedIndex: { source: "home" } });
    local.handle({ EstimateStorage: { sources: [] } });
    const estimated = () => events.filter((e) => "StorageEstimated" in (e as object)).map((e) => (e as any).StorageEstimated.usage);
    await waitUntil(() => estimated().length === 1);
    expect(estimated()).toEqual([900]);
    late.resolve(null);
    await waitUntil(() => estimated().length === 2);
    expect(estimated()).toEqual([900, 10]);
  });

  it("starts no read for an ask that was superseded while a deletion ran", async () => {
    const late = deferred<null>();
    let reads = 0;
    const { local, events } = setup(
      { estimate: async () => (reads++, { usage: 1, quota: 2 }) },
      stubClient({ discard: async () => { await late.promise; return null; } }),
    );
    local.handle({ DiscardSyncedIndex: { source: "home" } });
    local.handle({ EstimateStorage: { sources: [] } });
    local.handle({ EstimateStorage: { sources: [] } });
    late.resolve(null);
    await waitUntil(() => events.some((e) => "StorageEstimated" in (e as object)));
    expect(reads).toBe(1);
  });

  it("does not let the Server's Databases list hold the quota back", async () => {
    const { local, events } = setup({ estimate: async () => ({ usage: 1, quota: 2 }), exportSizes: () => new Promise(() => {}), storedTimeoutMs: 30 });
    local.handle({ EstimateStorage: { sources: ["home"] } });
    await waitUntil(() => events.length > 0);
    expect(events).toEqual([{ StorageEstimated: { usage: 1, quota: 2, databases: [{ source: "home", export_size: null, stored_bytes: null }] } }]);
  });

  it("answers only the latest of overlapping asks", async () => {
    const first = deferred<{ usage: number; quota: number }>();
    let calls = 0;
    const { local, events } = setup({ estimate: () => (++calls === 1 ? first.promise : Promise.resolve({ usage: 2, quota: 3 })) });
    local.handle({ EstimateStorage: { sources: [] } });
    await new Promise((r) => setTimeout(r, 10));
    local.handle({ EstimateStorage: { sources: [] } });
    await waitUntil(() => events.length > 0);
    first.resolve({ usage: 1, quota: 3 });
    await new Promise((r) => setTimeout(r, 20));
    expect(events).toEqual([{ StorageEstimated: { usage: 2, quota: 3, databases: [] } }]);
  });
});

describe("LocalSearch: what is kept for the next visit", () => {
  it("applies the changes the model says", () => {
    const { local, kept, store } = setup();
    expect(local.handle({ PersistSearchLocally: { sources: ["home", "work"] } })).toBe(true);
    expect(kept.load()).toEqual(["home", "work"]);
    local.handle({ PersistSearchLocally: { sources: ["home"] } });
    expect(kept.load()).toEqual(["home"]);
    local.handle({ PersistSearchLocally: { sources: [] } });
    expect(store.data.size).toBe(0);
  });

  it("never writes back an id it did not change, so another tab's removal stands", () => {
    const { local, kept } = setup();
    local.handle({ PersistSearchLocally: { sources: ["home"] } });
    kept.apply([], ["home"]); // another tab turned it off
    local.handle({ PersistSearchLocally: { sources: ["home", "work"] } });
    expect(kept.load()).toEqual(["work"]);
  });

  it("two tabs over one storage keep each other's toggles", () => {
    const store = memory();
    const a = setup({}, stubClient(), [], store);
    const b = setup({}, stubClient(), [], store);
    a.local.handle({ PersistSearchLocally: { sources: ["home"] } });
    b.local.handle({ PersistSearchLocally: { sources: ["work"] } });
    expect(a.kept.load().sort()).toEqual(["home", "work"]);
    a.local.handle({ PersistSearchLocally: { sources: [] } });
    expect(b.kept.load()).toEqual(["work"]);
  });

  it("another tab's sign-out takes the entry, and this tab writes back only what the model adds afterwards", async () => {
    const store = memory();
    const bus = { listeners: [] as ((m: Wipe) => void)[] };
    const onWipe = (l: (m: Wipe) => void) => (bus.listeners.push(l), () => void 0);
    const a = setup({}, stubClient({ wipe: async () => (bus.listeners.forEach((l) => l({ ...key })), null) }), ["home"], store);
    const b = setup({ onWipe }, stubClient(), ["home"], store);
    b.local.handle({ PersistSearchLocally: { sources: ["home"] } });
    await a.local.wipe();
    expect(store.data.size).toBe(0);
    b.local.handle({ PersistSearchLocally: { sources: ["work"] } });
    expect(b.kept.load()).toEqual(["work"]);
  });

  it("another User's or another Database's wipe message changes nothing", () => {
    const listeners: ((m: { server: string; user: string; database?: string }) => void)[] = [];
    const { local, kept } = setup({ onWipe: (l) => (listeners.push(l), () => void 0) });
    listeners.forEach((l) => l({ ...key, user: "bob" }));
    listeners.forEach((l) => l({ ...key, database: "home" }));
    local.handle({ PersistSearchLocally: { sources: ["home"] } });
    expect(kept.load()).toEqual(["home"]);
  });

  it("restores the kept ones as expected, and warns Evicted for one the browser dropped, which is then not expected again", async () => {
    const { local, events, kept } = setup(
      {},
      stubClient({ restore: async ({ database }: { database: string }) => (database === "home" ? { status: "restored", lastSynced: 4000, storedBytes: 5 } : { status: "none" }) }),
      ["home", "work"],
    );
    await local.restoreKept();
    expect(events).toContainEqual({ SearchLocallyRestoring: { source: "home" } });
    expect(events).toContainEqual({ SearchLocallyRestored: { source: "home", age_secs: 1000 } });
    expect(events).toContainEqual({ SourceStorageChanged: { source: "work", problem: "Evicted" } });
    expect(events).toContainEqual({ SearchLocallyRestoreEnded: { source: "work" } });
    expect(kept.load()).toEqual(["home"]);
  });

  it("warns Damaged, not Evicted, for an index locate64 found damaged and deleted", async () => {
    const { local, events, kept } = setup({}, stubClient({ restore: async () => ({ status: "damaged" }) }), ["home"]);
    await local.restoreKept();
    expect(events).toContainEqual({ SourceStorageChanged: { source: "home", problem: "Damaged" } });
    expect(events.some((e) => typeof e === "object" && "SourceStorageChanged" in e && (e as any).SourceStorageChanged.problem === "Evicted")).toBe(false);
    expect(kept.load()).toEqual([]);
  });

  it("starts nothing when nothing was kept, so a page that never searched locally never starts the Worker", async () => {
    let started = false;
    const { local, events } = setup({}, stubClient({ start: async () => ((started = true), { state: "ready" }), restore: async () => ((started = true), { status: "none" }) }));
    await local.restoreKept();
    expect(started).toBe(false);
    expect(events).toEqual([]);
  });

  it("a cancelled restore sends no warning and is no longer expected", async () => {
    const { local, events, kept } = setup({}, stubClient({ restore: async () => ({ status: "cancelled" }) }), ["home"]);
    await local.restoreKept();
    expect(events.some((e) => typeof e === "object" && "SourceStorageChanged" in e)).toBe(false);
    expect(events).toContainEqual({ SearchLocallyRestoreEnded: { source: "home" } });
    expect(kept.load()).toEqual([]);
  });

  it("a restore that throws, or finds a newer build's data, leaves the kept toggle alone", async () => {
    for (const restore of [async () => Promise.reject(new Error("worker gone")), async () => ({ status: "newer-build" })]) {
      const { local, events, kept } = setup({}, stubClient({ restore }), ["home"]);
      await local.restoreKept();
      expect(kept.load()).toEqual(["home"]);
      expect(events).toContainEqual({ SearchLocallyRestoreEnded: { source: "home" } });
    }
  });

  it("any thrown restore warns Unavailable, not only the Worker's own 'unavailable'", async () => {
    const { local, events } = setup({}, stubClient({ restore: async () => Promise.reject(new Error("wasm trap")) }), ["home"]);
    await local.restoreKept();
    expect(events).toContainEqual({ SourceStorageChanged: { source: "home", problem: "Unavailable" } });
  });

  it("an unavailable Worker at start-up keeps the toggle and says why", async () => {
    const { LocalError } = await import("../src/lib/local/client");
    const { local, events, kept } = setup({}, stubClient({ restore: async () => Promise.reject(new LocalError("unavailable")) }), ["home"]);
    await local.restoreKept();
    expect(kept.load()).toEqual(["home"]);
    expect(events).toContainEqual({ SourceStorageChanged: { source: "home", problem: "Unavailable" } });
  });

  it("a controller that was closed during the restore writes nothing when it ends", async () => {
    const slow = deferred<unknown>();
    const { local, kept } = setup({}, stubClient({ restore: async () => slow.promise }), ["home"]);
    const restoring = local.restoreKept();
    local.close();
    slow.resolve({ status: "none" });
    await restoring;
    local.handle({ PersistSearchLocally: { sources: [] } });
    expect(kept.load()).toEqual(["home"]);
  });

  it("a Database whose restore is still running stays kept when the model reports another one", async () => {
    const slow = deferred<unknown>();
    const { local, kept } = setup(
      {},
      stubClient({ restore: async ({ database }: { database: string }) => (database === "work" ? slow.promise : { status: "restored", lastSynced: 1, storedBytes: 1 }) }),
      ["home", "work"],
    );
    const restoring = local.restoreKept();
    local.handle({ PersistSearchLocally: { sources: ["home"] } });
    expect(kept.load().sort()).toEqual(["home", "work"]);
    slow.resolve({ status: "restored", lastSynced: 1, storedBytes: 1 });
    await restoring;
    expect(kept.load().sort()).toEqual(["home", "work"]);
  });

  it("turning the toggle off removes it from what is kept, even for one the model never listed", async () => {
    const { local, kept } = setup({}, stubClient(), ["home"]);
    await local.discard("home");
    expect(kept.load()).toEqual([]);
  });

  it("a kept Database that is not in the session's list is deleted and forgotten, only when the list is known", async () => {
    const restored: string[] = [];
    const discarded: string[] = [];
    const client = stubClient({
      restore: async ({ database }: { database: string }) => (restored.push(database), { status: "restored", lastSynced: 1, storedBytes: 1 }),
      discard: async ({ database }: { database: string }) => (discarded.push(database), null),
    });
    const one = setup({ currentUser: async () => "alice" }, client, ["home", "gone"]);
    await one.local.restoreKept(["home"]);
    expect(restored).toEqual(["home"]);
    expect(discarded).toEqual(["gone"]);
    expect(one.kept.load()).toEqual(["home"]);
    const unknown = setup({ currentUser: async () => "alice" }, stubClient({ restore: async () => ({ status: "newer-build" }) }), ["home", "gone"]);
    await unknown.local.restoreKept(undefined);
    expect(unknown.kept.load().sort()).toEqual(["gone", "home"]);
  });

  it("a Worker that cannot search moves the Source to the Server and does not forget the toggle", async () => {
    const { LocalError } = await import("../src/lib/local/client");
    const { local, events, kept } = setup({}, stubClient({ search: async () => Promise.reject(new LocalError("unavailable")) }), ["home"]);
    await local.search({ generation: 1, source: "home", query: "a", order: "ranked" });
    expect(events).toContainEqual({ LocalSearchUnavailable: { source: "home" } });
    expect(events.some((e) => typeof e === "object" && "LastSyncedChanged" in e)).toBe(false);
    expect(kept.load()).toEqual(["home"]);
    expect(events).toContainEqual({ SourceStorageChanged: { source: "home", problem: "Unavailable" } });
  });

  it("sign-out clears it, and what the model says afterwards is not written back", async () => {
    const { local, kept, store } = setup({}, stubClient(), ["home"]);
    await local.wipe();
    expect(kept.load()).toEqual([]);
    expect(store.data.size).toBe(0);
    local.handle({ PersistSearchLocally: { sources: ["home"] } });
    expect(store.data.size).toBe(0);
  });

  it("sign-out clears it even when the files cannot be deleted in time", async () => {
    const { local, kept } = setup({ wipeDirect: async () => Promise.reject(new Error("locked")), wipeTimeoutMs: 5 }, stubClient({ state: { state: "failed" } }), ["home"]);
    await expect(local.wipe()).rejects.toThrow();
    expect(kept.load()).toEqual([]);
  });
});

type Wipe = { server: string; user: string; database?: string; removedAt?: number };
function bus() {
  const listeners: ((m: Wipe) => void)[] = [];
  return { listeners, onWipe: (l: (m: Wipe) => void) => (listeners.push(l), () => void 0), say: (m: Wipe) => listeners.forEach((l) => l(m)) };
}
const lastSynced = (source: string) => ({ LastSyncedChanged: { source, age_secs: null } });

describe("LocalSearch: another tab signs out and the same User signs in again", () => {
  it("moves what the model searched locally to the Server, writes nothing, and keeps working", async () => {
    const b = bus();
    const calls: string[] = [];
    const { local, events, kept, store } = setup(
      { onWipe: b.onWipe },
      stubClient({
        sync: async () => (calls.push("sync"), { status: "cancelled" }),
        discard: async () => (calls.push("discard"), null),
        search: async () => (calls.push("search"), { hits: [], capped: false }),
      }),
      ["home"],
    );
    local.handle({ PersistSearchLocally: { sources: ["home"] } });
    kept.clear(); // the other tab's sign-out
    b.say({ ...key });
    expect(events).toContainEqual(lastSynced("home"));
    local.handle({ PersistSearchLocally: { sources: [] } }); // the model, having moved it to the Server
    expect(store.data.size).toBe(0);
    // the same User is back: nothing is swallowed
    local.handle({ RunLocalSearch: { generation: 1, source: "work", query: "a", order: "ranked" } });
    local.handle({ SyncNow: { source: "work" } });
    local.handle({ DiscardSyncedIndex: { source: "work" } });
    await waitUntil(() => calls.length >= 3);
    expect(calls.sort()).toEqual(["discard", "search", "sync"]);
    local.handle({ PersistSearchLocally: { sources: ["work"] } });
    expect(kept.load()).toEqual(["work"]);
  });

  it("a Database being restored is not written back either", async () => {
    const b = bus();
    const slow = deferred<unknown>();
    const { local, kept } = setup({ onWipe: b.onWipe }, stubClient({ restore: async () => slow.promise }), ["home"]);
    const restoring = local.restoreKept();
    kept.clear();
    b.say({ ...key });
    kept.apply(["home"], []); // signed in again elsewhere and turned it on
    slow.resolve({ status: "cancelled" });
    await restoring;
    expect(kept.load()).toEqual(["home"]);
  });

  it("a late message of a deletion made before this controller existed is ignored", () => {
    const b = bus();
    const { local, events, kept } = setup({ onWipe: b.onWipe }, stubClient(), ["home"]);
    local.handle({ PersistSearchLocally: { sources: ["home"] } });
    b.say({ ...key, removedAt: 1000 });
    expect(events).toEqual([]);
    b.say({ ...key, removedAt: 6_000_000 });
    expect(events).toContainEqual(lastSynced("home"));
    expect(kept.load()).toEqual(["home"]);
  });
});

describe("LocalSearch: discarding while a restore is late", () => {
  it("a late restored answer does not turn a Source back on that a discard is removing", async () => {
    const slow = deferred<unknown>();
    const timers: (() => void)[] = [];
    const gate = deferred<null>();
    const { local, events } = setup(
      { setTimeout: (fn) => (timers.push(fn), timers.length), clearTimeout: () => {}, restoreTimeoutMs: 10 },
      stubClient({ restore: async () => slow.promise, discard: async () => gate.promise }),
      ["home"],
    );
    const restoring = local.restoreKept();
    await waitUntil(() => timers.length > 0);
    timers[0]();
    await restoring;
    const discarding = local.discard("home"); // the discard is pending in the Worker
    slow.resolve({ status: "restored", lastSynced: 4000, storedBytes: 5 });
    await new Promise((r) => setTimeout(r, 10));
    expect(events.some((e) => typeof e === "object" && "SearchLocallyRestored" in e)).toBe(false);
    gate.resolve(null);
    await discarding;
  });
});

describe("LocalSearch: a stale tab does not undo another tab's toggle", () => {
  it("an index another tab removed is not removed from what is kept when it was turned on again", async () => {
    const { LocalError } = await import("../src/lib/local/client");
    const { local, kept } = setup({}, stubClient({ search: async () => Promise.reject(new LocalError("index-removed")) }), ["home"]);
    local.handle({ PersistSearchLocally: { sources: ["home"] } });
    kept.apply([], ["home"]); // the other tab turned it off ...
    kept.apply(["home"], []); // ... and on again
    await local.search({ generation: 1, source: "home", query: "a", order: "ranked" });
    local.handle({ PersistSearchLocally: { sources: [] } });
    expect(kept.load()).toEqual(["home"]);
  });

  it("an evicted one (no-index) is forgotten", async () => {
    const { LocalError } = await import("../src/lib/local/client");
    const { local, kept } = setup({}, stubClient({ search: async () => Promise.reject(new LocalError("no-index")) }), ["home"]);
    local.handle({ PersistSearchLocally: { sources: ["home"] } });
    await local.search({ generation: 1, source: "home", query: "a", order: "ranked" });
    local.handle({ PersistSearchLocally: { sources: [] } });
    expect(kept.load()).toEqual([]);
  });
});

describe("LocalSearch: deleting a kept Database the list no longer has", () => {
  const client = (discarded: string[]) =>
    stubClient({ restore: async () => ({ status: "newer-build" }), discard: async ({ database }: { database: string }) => (discarded.push(database), null) });

  it("deletes after the same User is confirmed", async () => {
    const discarded: string[] = [];
    const t = setup({ currentUser: async () => "alice" }, client(discarded), ["home", "gone"]);
    await t.local.restoreKept(["home"]);
    await waitUntil(() => discarded.length > 0);
    expect(discarded).toEqual(["gone"]);
    expect(t.kept.load()).toEqual(["home"]);
  });

  it.each([
    ["another User", async () => "bob"],
    ["the Guest", async () => null],
    ["an error", async () => Promise.reject(new Error("offline"))],
  ])("deletes nothing when the check says %s", async (_n, currentUser) => {
    const discarded: string[] = [];
    const t = setup({ currentUser }, client(discarded), ["home", "gone"]);
    await t.local.restoreKept(["home"]);
    await new Promise((r) => setTimeout(r, 10));
    expect(discarded).toEqual([]);
    expect(t.kept.load().sort()).toEqual(["gone", "home"]);
  });

  it("deletes nothing when the check does not answer in time, and restores only the listed ones", async () => {
    const discarded: string[] = [];
    const restored: string[] = [];
    const timers: (() => void)[] = [];
    const t = setup(
      { currentUser: () => new Promise<string>(() => {}), setTimeout: (fn) => (timers.push(fn), timers.length), clearTimeout: () => {}, currentUserTimeoutMs: 10 },
      stubClient({
        restore: async ({ database }: { database: string }) => (restored.push(database), { status: "newer-build" }),
        discard: async ({ database }: { database: string }) => (discarded.push(database), null),
      }),
      ["home", "gone"],
    );
    const done = t.local.restoreKept(["home"]);
    await waitUntil(() => timers.length > 0);
    timers[0]();
    await done;
    expect(discarded).toEqual([]);
    expect(restored).toEqual(["home"]);
    expect(t.kept.load().sort()).toEqual(["gone", "home"]);
  });

  it("restores only the listed ones when the check fails, and leaves the others kept", async () => {
    const restored: string[] = [];
    const t = setup({ currentUser: async () => "bob" }, stubClient({ restore: async ({ database }: { database: string }) => (restored.push(database), { status: "newer-build" }) }), ["home", "gone"]);
    await t.local.restoreKept(["home"]);
    expect(restored).toEqual(["home"]);
    expect(t.kept.load().sort()).toEqual(["gone", "home"]);
  });

  it("deletes nothing without a way to check", async () => {
    const discarded: string[] = [];
    const t = setup({}, client(discarded), ["home", "gone"]);
    await t.local.restoreKept(["home"]);
    await new Promise((r) => setTimeout(r, 10));
    expect(discarded).toEqual([]);
  });
});

describe("LocalSearch: closing", () => {
  it("clears the restore timer", async () => {
    const cleared: unknown[] = [];
    const slow = deferred<unknown>();
    const { local } = setup({ setTimeout: () => "timer", clearTimeout: (h) => cleared.push(h) }, stubClient({ restore: async () => slow.promise }), ["home"]);
    void local.restoreKept();
    await new Promise((r) => setTimeout(r, 5));
    local.close();
    expect(cleared).toContain("timer");
  });
});

describe("LocalSearch: a restore the Worker never answers", () => {
  const timed = () => {
    const timers: (() => void)[] = [];
    return { timers, deps: { setTimeout: (fn: () => void) => (timers.push(fn), timers.length), clearTimeout: () => {}, restoreTimeoutMs: 10 } };
  };

  it("ends the loading state and keeps the id, and a late answer still applies", async () => {
    const slow = deferred<unknown>();
    const t = timed();
    const { local, events, kept } = setup(t.deps, stubClient({ restore: async () => slow.promise }), ["home"]);
    const restoring = local.restoreKept();
    await waitUntil(() => t.timers.length > 0);
    t.timers[0]();
    await restoring;
    expect(events).toContainEqual({ SearchLocallyRestoreEnded: { source: "home" } });
    expect(kept.load()).toEqual(["home"]);
    slow.resolve({ status: "restored", lastSynced: 4000, storedBytes: 5 });
    await waitUntil(() => events.some((e) => typeof e === "object" && "SearchLocallyRestored" in e));
    expect(events).toContainEqual({ SearchLocallyRestored: { source: "home", age_secs: 1000 } });
    expect(kept.load()).toEqual(["home"]);
  });

  it("a late answer that the copy was damaged or evicted still warns, and the id is no longer kept", async () => {
    for (const [status, problem] of [["damaged", "Damaged"], ["evicted", "Evicted"]] as const) {
      const slow = deferred<unknown>();
      const t = timed();
      const { local, events, kept } = setup(t.deps, stubClient({ restore: async () => slow.promise }), ["home"]);
      const restoring = local.restoreKept();
      await waitUntil(() => t.timers.length > 0);
      t.timers[0]();
      await restoring;
      slow.resolve({ status });
      await waitUntil(() => events.some((e) => typeof e === "object" && "SourceStorageChanged" in e));
      expect(events).toContainEqual({ SourceStorageChanged: { source: "home", problem } });
      expect(kept.load()).toEqual([]);
    }
  });

  it("a late damaged answer is dropped when the person has turned the toggle on meanwhile", async () => {
    const slow = deferred<unknown>();
    const t = timed();
    const { local, events } = setup(t.deps, stubClient({ restore: async () => slow.promise }), ["home"]);
    const restoring = local.restoreKept();
    await waitUntil(() => t.timers.length > 0);
    t.timers[0]();
    await restoring;
    local.handle({ PersistSearchLocally: { sources: ["home"] } });
    slow.resolve({ status: "damaged" });
    await new Promise((r) => setTimeout(r, 10));
    expect(events.some((e) => typeof e === "object" && "SourceStorageChanged" in e && (e as any).SourceStorageChanged.problem === "Damaged")).toBe(false);
  });

  it("a sync that failed after locate64 deleted a damaged copy warns Damaged and no longer expects it", async () => {
    const { local, events, kept } = setup({}, stubClient({ sync: async () => ({ status: "failed", kind: "network", message: null, lost: "damaged" }) }), ["home"]);
    await local.sync("home");
    expect(events).toContainEqual({ SyncFailed: { source: "home" } });
    expect(events).toContainEqual({ SourceStorageChanged: { source: "home", problem: "Damaged" } });
    expect(kept.load()).toEqual([]);
  });

  it("a late answer is dropped when the person has turned the toggle on meanwhile", async () => {
    const slow = deferred<unknown>();
    const t = timed();
    const { local, events } = setup(t.deps, stubClient({ restore: async () => slow.promise }), ["home"]);
    const restoring = local.restoreKept();
    await waitUntil(() => t.timers.length > 0);
    t.timers[0]();
    await restoring;
    local.handle({ PersistSearchLocally: { sources: ["home"] } });
    slow.resolve({ status: "restored", lastSynced: 4000, storedBytes: 5 });
    await new Promise((r) => setTimeout(r, 10));
    expect(events.some((e) => typeof e === "object" && "SearchLocallyRestored" in e)).toBe(false);
  });
});

describe("LocalSearch: the stored bytes of the confirmation are bounded", () => {
  it("shows the size the Server gave when the Worker does not answer", async () => {
    const never = new Promise<number>(() => {});
    const timers: (() => void)[] = [];
    const { local, events } = setup({ setTimeout: (fn) => (timers.push(fn), timers.length), clearTimeout: () => {}, storedTimeoutMs: 10 }, stubClient({ stored: () => never }));
    local.handle({ LookUpExportSize: { source: "home" } });
    await waitUntil(() => timers.length > 0);
    timers[0]();
    await waitUntil(() => events.length > 0);
    expect(events).toEqual([{ ExportSizeReceived: { source: "home", bytes: 1000, stored_bytes: null } }]);
  });
});

async function waitUntil(check: () => boolean) {
  for (let i = 0; i < 100 && !check(); i++) await new Promise((r) => setTimeout(r, 2));
}
