import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { Host, type HostDeps } from "../src/lib/host";
import { LocalClient } from "../src/lib/local/client";
import { LocalSearch } from "../src/lib/local/controller";
import { processLocks } from "../src/lib/local/locks";
import { handle } from "../src/lib/local/protocol";
import { SyncService } from "../src/lib/local/service";
import { buildPlatform } from "../src/lib/platform";
import { SearchLocallyStore } from "../src/lib/local/enabled";
import { LocalState } from "../src/lib/storage";
import type { ModelCommand, Model } from "../src/lib/types";
import { fakeApi, fakeServer, newRoot, tree } from "./local-support";

// The real model with `local_search` on (the toggles are search-window/20): what the web host must do
// with its sync commands. Needs `npm run wasm`.
const wasmFile = join(process.cwd(), "src/lib/wasm/locate64_wasm_bg.wasm");
const built = existsSync(wasmFile);

const BASE = "https://nas.example/app/";
const key = { server: "https://nas.example/app", user: "alice" };

/** A page's localStorage, which a reload keeps. */
function memoryStore() {
  const data = new Map<string, string>();
  return { data, getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => void data.set(k, v), removeItem: (k: string) => void data.delete(k) };
}

async function open(metered: boolean, guest = false, page: { root?: ReturnType<typeof newRoot>; browserStore?: ReturnType<typeof memoryStore> } = {}) {
  const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
  wasm.initSync({ module: readFileSync(wasmFile) });
  const platform = {
    ...buildPlatform({ navigator: { language: "en-US", connection: { saveData: metered } }, timeZone: "UTC", serverName: "Nas", contentPermission: true, viewer: guest ? "guest" : "user" }),
    local_search: true,
  };
  const model: Model = new wasm.SearchWindowModel(JSON.stringify([{ id: "home", server: "https://nas.example/app", display_name: "Home" }]), JSON.stringify(platform));
  const everything: ModelCommand[] = [];
  const dispatch = model.dispatch.bind(model);
  model.dispatch = (e: string) => {
    const out = dispatch(e);
    everything.push(...(JSON.parse(out) as ModelCommand[]));
    return out;
  };
  const root = page.root ?? newRoot();
  const browserStore = page.browserStore ?? memoryStore();
  const kept = new SearchLocallyStore(browserStore, key);
  const server = fakeServer(["aa", "bb"]);
  const service = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: server.fetch, now: () => 5_000_000, busy: () => {} });
  const running = new Map<number, AbortController>();
  const worker: any = { sent: [], onmessage: null, onerror: null, terminate() {}, postMessage(m: any) { void handle(service, m, (r) => queueMicrotask(() => worker.onmessage?.({ data: r })), running); } };
  const client = new LocalClient(() => worker);
  const started = client.start();
  worker.onmessage({ data: { type: "ready" } });
  await started;
  const commands: ModelCommand[] = [];
  const events: any[] = [];
  let local!: LocalSearch;
  const deps: HostDeps = {
    fetch: (async () => new Response("{}", { status: 200 })) as unknown as typeof fetch,
    base: BASE,
    state: new LocalState({ getItem: () => null, setItem: () => {}, removeItem: () => {} }, "/app/"),
    clipboard: { copy: async () => true },
    download: () => {},
    setTimeout: () => 1,
    clearTimeout: () => {},
    now: () => 5_000,
    onView: vi.fn(),
    onNotice: vi.fn(),
    onLanguage: vi.fn(),
    onSignedOut: vi.fn(),
    navigate: vi.fn(),
    local: (send) => {
      local = new LocalSearch({ client, wipeDirect: async () => {}, discardDirect: async () => {}, key, base: BASE, send: (e) => (events.push(e), send(e)), now: () => 5_000_000, timeZone: "UTC", persist: async () => true, enabled: kept, exportSize: async () => 4096 });
      const inner = local.handle.bind(local);
      local.handle = (c) => (commands.push(c), inner(c));
      return local;
    },
  };
  const host = new Host(model, deps);
  host.start({ admin: false, username: guest ? null : "alice", guest });
  /** Waits until a sync of the Source has ended (the controller reported it), however the Worker's chain gets there. */
  const flush = (count = 1) =>
    vi.waitFor(() => expect(events.filter((e) => "SyncFinished" in e || "SyncFailed" in e)).toHaveLength(count), { timeout: 5_000, interval: 2 });
  const row = () => host.view().sidebar.groups.flatMap((g: any) => g.rows ?? []).find((r: any) => r.source === "home");
  return { host, events, commands, everything, root, flush, row, server, service, kept, browserStore, onSignedOut: deps.onSignedOut as ReturnType<typeof vi.fn> };
}

const syncs = (commands: ModelCommand[]) => commands.filter((c) => "SyncSource" in c);

describe.skipIf(!built)("the web host with local search on, over the real model", () => {
  it("syncs after the confirmation, stores the Chunks and shows the age", async () => {
    const t = await open(false);
    t.host.send({ SearchLocallyToggled: { source: "home", enabled: true } });
    t.host.send({ ExportSizeReceived: { source: "home", bytes: 100, stored_bytes: null } });
    expect(syncs(t.commands)).toEqual([]);
    t.host.send({ SearchLocallyConfirmed: { source: "home" } });
    expect(syncs(t.commands)).toEqual([{ SyncSource: { source: "home", trigger: "Manual" } }]);
    await t.flush();
    expect(tree(t.root).some((f) => f.includes("/chunks/"))).toBe(true);
    expect(t.row().search_locally).toBeTruthy();
  });

  it("never starts a sync by itself on a metered connection, offers it, and a manual start works", async () => {
    const t = await open(true);
    t.host.send({ SearchLocallyToggled: { source: "home", enabled: true } });
    t.host.send({ ExportSizeReceived: { source: "home", bytes: 100, stored_bytes: null } });
    t.host.send({ SearchLocallyConfirmed: { source: "home" } }); // the User confirmed after the warning
    await t.flush();
    const before = syncs(t.commands).length;
    expect(before).toBe(1);
    t.host.send({ IndexUpdated: { source: "home" } });
    expect(syncs(t.commands)).toHaveLength(before); // no automatic start
    expect(JSON.stringify(t.row())).toContain("sync_available");
    t.host.send({ SyncRequested: { source: "home" } });
    expect(syncs(t.commands)).toHaveLength(before + 1);
    expect((syncs(t.commands).at(-1) as any).SyncSource.trigger).toBe("Manual");
  });

  it("starts the sync by itself on an unmetered connection when the Index is updated", async () => {
    const t = await open(false);
    t.host.send({ SearchLocallyToggled: { source: "home", enabled: true } });
    t.host.send({ ExportSizeReceived: { source: "home", bytes: 100, stored_bytes: null } });
    t.host.send({ SearchLocallyConfirmed: { source: "home" } });
    await t.flush();
    t.host.send({ IndexUpdated: { source: "home" } });
    expect((syncs(t.commands).at(-1) as any).SyncSource.trigger).toBe("Automatic");
  });

  it("shows a storage warning on the row for a refused persist, and clears it when it is granted", async () => {
    const t = await open(false);
    t.host.send({ SearchLocallyToggled: { source: "home", enabled: true } });
    t.host.send({ ExportSizeReceived: { source: "home", bytes: 100, stored_bytes: null } });
    t.host.send({ SearchLocallyConfirmed: { source: "home" } });
    t.host.send({ SourceStorageChanged: { source: "home", problem: "Refused" } });
    expect(t.row().storage_warning).toMatchObject({ id: "warning-storage-refused" });
    t.host.send({ SourceStorageChanged: { source: "home", problem: null } });
    expect(t.row().storage_warning ?? null).toBeNull();
  });

  it("a search on an index removed meanwhile never shows the empty answer: the model runs the Query on the Server", async () => {
    const t = await open(false);
    t.host.send({ SearchLocallyToggled: { source: "home", enabled: true } });
    t.host.send({ ExportSizeReceived: { source: "home", bytes: 100, stored_bytes: null } });
    t.host.send({ SearchLocallyConfirmed: { source: "home" } });
    await t.flush();
    await t.service.discard({ key, database: "home" }); // another tab deleted it
    t.host.send({ QueryChanged: "a" });
    const debounce = t.everything.filter((c) => "ScheduleDebounce" in c).at(-1) as any;
    t.host.send({ DebounceElapsed: { generation: debounce.ScheduleDebounce.generation } });
    expect(t.commands.some((c) => "RunLocalSearch" in c)).toBe(true);
    t.host.send({ ServerPauseElapsed: { generation: debounce.ScheduleDebounce.generation } });
    await vi.waitFor(() => expect(t.everything.some((c) => "StartServerSearch" in c)).toBe(true), { timeout: 5_000, interval: 2 });
    expect((t.everything.find((c) => "StartServerSearch" in c) as any).StartServerSearch.query).toBe("a");
    expect(JSON.stringify(t.host.view())).not.toContain("no-results");
  });

  it("asks the Server for the Export size when the toggle goes on, and shows it in the confirmation", async () => {
    const t = await open(false);
    t.host.send({ SearchLocallyToggled: { source: "home", enabled: true } });
    await vi.waitFor(() => expect(t.row().search_locally.confirmation.export_size).toBe(4096), { timeout: 5_000, interval: 2 });
    expect(t.row().search_locally.confirmation).toMatchObject({ stored_bytes: null, lookup_failed: false, metered: false });
  });

  it("keeps the toggle for the next visit, restores it with its age after a reload, and the Hits come from the Synced index", async () => {
    const browserStore = memoryStore();
    const first = await open(false, false, { browserStore });
    first.host.send({ SearchLocallyToggled: { source: "home", enabled: true } });
    first.host.send({ ExportSizeReceived: { source: "home", bytes: 100, stored_bytes: null } });
    first.host.send({ SearchLocallyConfirmed: { source: "home" } });
    await first.flush();
    expect(first.kept.load()).toEqual(["home"]);
    first.host.close();

    // a reload: a new page over the same OPFS and localStorage
    const second = await open(false, false, { root: first.root, browserStore });
    await vi.waitFor(() => expect(second.row().search_locally?.enabled).toBe(true), { timeout: 5_000, interval: 2 });
    expect(second.row().last_synced).toMatchObject({ id: "sidebar-last-synced" });
    expect(second.events.some((e: any) => "SearchLocallyRestored" in e)).toBe(true);
    // the confirmation is not asked again; the restored index looks for a newer version by itself (a conditional request)
    expect(second.row().search_locally.confirmation).toBeNull();
    expect(syncs(second.commands)).toEqual([{ SyncSource: { source: "home", trigger: "Automatic" } }]);
    await second.flush();
    // and the Hits of a Query come from the Synced index after the reload
    second.host.send({ QueryChanged: "a" });
    const debounce = second.everything.filter((c) => "ScheduleDebounce" in c).at(-1) as any;
    second.host.send({ DebounceElapsed: { generation: debounce.ScheduleDebounce.generation } });
    expect(second.commands.some((c) => "RunLocalSearch" in c)).toBe(true);
    await vi.waitFor(() => expect(second.events.some((e: any) => "LocalHitsReceived" in e && e.LocalHitsReceived.hits.length > 0)).toBe(true), { timeout: 5_000, interval: 2 });
    expect(second.everything.some((c) => "StartServerSearch" in c)).toBe(false);
  });

  it("a failed check after the restore leaves the toggle kept", async () => {
    const browserStore = memoryStore();
    const first = await open(false, false, { browserStore });
    first.host.send({ SearchLocallyToggled: { source: "home", enabled: true } });
    first.host.send({ ExportSizeReceived: { source: "home", bytes: 100, stored_bytes: null } });
    first.host.send({ SearchLocallyConfirmed: { source: "home" } });
    await first.flush();
    first.host.close();
    const second = await open(false, false, { root: first.root, browserStore });
    second.server.forceStatus = 500;
    await second.flush();
    expect(second.kept.load()).toEqual(["home"]);
  });

  it("turning the toggle off deletes the Chunks and forgets the toggle", async () => {
    const t = await open(false);
    t.host.send({ SearchLocallyToggled: { source: "home", enabled: true } });
    t.host.send({ ExportSizeReceived: { source: "home", bytes: 100, stored_bytes: null } });
    t.host.send({ SearchLocallyConfirmed: { source: "home" } });
    await t.flush();
    expect(tree(t.root).some((f) => f.includes("/chunks/"))).toBe(true);
    t.host.send({ SearchLocallyToggled: { source: "home", enabled: false } });
    await vi.waitFor(() => expect(tree(t.root).filter((f) => !f.includes(".probe"))).toEqual([]), { timeout: 5_000, interval: 2 });
    expect(t.kept.load()).toEqual([]);
  });

  it("signing out deletes the Chunks and the kept toggles of that User", async () => {
    const t = await open(false);
    t.host.send({ SearchLocallyToggled: { source: "home", enabled: true } });
    t.host.send({ ExportSizeReceived: { source: "home", bytes: 100, stored_bytes: null } });
    t.host.send({ SearchLocallyConfirmed: { source: "home" } });
    await t.flush();
    expect(t.browserStore.data.size).toBe(1);
    t.host.send({ UserMenuItemChosen: { item: "SignOut", server: null } });
    await vi.waitFor(() => expect(t.onSignedOut).toHaveBeenCalled(), { timeout: 5_000, interval: 2 });
    expect(t.browserStore.data.size).toBe(0);
    expect(tree(t.root).filter((f) => !f.includes(".probe"))).toEqual([]);
  });

  it("the Guest has no local search: no controller, nothing is stored", async () => {
    const t = await open(false, true);
    t.host.send({ SearchLocallyToggled: { source: "home", enabled: true } });
    expect(syncs(t.commands)).toEqual([]);
    expect(tree(t.root)).toEqual([]);
  });
});

describe.skipIf(!built)("another tab's sign-out, with two Sources over the real model", () => {
  it("writes nothing back, so an entry a later sign-in wrote stays as it is", async () => {
    const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
    wasm.initSync({ module: readFileSync(wasmFile) });
    const platform = { ...buildPlatform({ navigator: { language: "en-US" }, timeZone: "UTC", serverName: "Nas", contentPermission: true }), local_search: true };
    const sources = ["home", "work"].map((id) => ({ id, server: "https://nas.example/app", display_name: id }));
    const model: Model = new wasm.SearchWindowModel(JSON.stringify(sources), JSON.stringify(platform));
    const store = memoryStore();
    const writes: string[] = [];
    const watched = { ...store, setItem: (k: string, v: string) => (writes.push(v), store.setItem(k, v)), removeItem: (k: string) => (writes.push("removed"), store.removeItem(k)) };
    const kept = new SearchLocallyStore(watched, key);
    const listeners: ((m: { server: string; user: string }) => void)[] = [];
    let local!: LocalSearch;
    const send = (e: unknown) => {
      for (const c of JSON.parse(model.dispatch(JSON.stringify(e))) as ModelCommand[]) local.handle(c);
    };
    const client = {
      sync: async () => ({ status: "synced", lastSynced: 4000 }),
      restore: async () => ({ status: "none" }),
      discard: async () => null,
      wipe: async () => null,
      stored: async () => 0,
      search: async () => ({ hits: [], capped: false }),
      start: async () => ({ state: "ready" }),
      state: { state: "ready" },
      close: () => {},
      onBusy: () => () => {},
    } as unknown as ConstructorParameters<typeof LocalSearch>[0]["client"];
    local = new LocalSearch({
      client, wipeDirect: async () => {}, discardDirect: async () => {}, key, base: BASE, send, now: () => 5_000_000, timeZone: "UTC",
      enabled: kept, exportSize: async () => 10, onWipe: (l) => (listeners.push(l), () => {}),
    });
    for (const source of ["home", "work"]) {
      send({ SearchLocallyToggled: { source, enabled: true } });
      send({ ExportSizeReceived: { source, bytes: 10, stored_bytes: null } });
      send({ SearchLocallyConfirmed: { source } });
    }
    await vi.waitFor(() => expect(kept.load().sort()).toEqual(["home", "work"]));
    // another tab signed out, and a sign-in there wrote a newer entry
    store.data.clear();
    new SearchLocallyStore(store, key).apply(["fresh"], []);
    writes.length = 0;
    listeners.forEach((l) => l({ ...key }));
    expect(writes).toEqual([]);
    expect(kept.load()).toEqual(["fresh"]);
  });
});
