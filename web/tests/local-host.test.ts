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
import { LocalState } from "../src/lib/storage";
import type { ModelCommand, Model } from "../src/lib/types";
import { fakeApi, fakeServer, newRoot, tree } from "./local-support";

// The real model with `local_search` on (the toggles are search-window/20): what the web host must do
// with its sync commands. Needs `npm run wasm`.
const wasmFile = join(process.cwd(), "src/lib/wasm/locate64_wasm_bg.wasm");
const built = existsSync(wasmFile);

const BASE = "https://nas.example/app/";
const key = { server: "https://nas.example/app", user: "alice" };

async function open(metered: boolean, guest = false) {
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
  const root = newRoot();
  const server = fakeServer(["aa", "bb"]);
  const service = new SyncService({ api: fakeApi(), root: root as never, locks: processLocks(), fetch: server.fetch, now: () => 5_000_000 });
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
    clipboard: { writeText: async () => {} },
    download: () => {},
    setTimeout: () => 1,
    clearTimeout: () => {},
    now: () => 5_000,
    onView: vi.fn(),
    onNotice: vi.fn(),
    onLanguage: vi.fn(),
    onSignedOut: vi.fn(),
    local: (send) => {
      local = new LocalSearch({ client, wipeDirect: async () => {}, discardDirect: async () => {}, key, base: BASE, send: (e) => (events.push(e), send(e)), now: () => 5_000_000, timeZone: "UTC", persist: async () => true });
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
  return { host, events, commands, everything, root, flush, row, server, service };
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

  it("the Guest has no local search: no controller, nothing is stored", async () => {
    const t = await open(false, true);
    t.host.send({ SearchLocallyToggled: { source: "home", enabled: true } });
    expect(syncs(t.commands)).toEqual([]);
    expect(tree(t.root)).toEqual([]);
  });
});
