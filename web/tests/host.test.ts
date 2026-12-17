import { describe, expect, it, vi } from "vitest";
import { Host, type HostDeps } from "../src/lib/host";
import { LocalState } from "../src/lib/storage";
import { hitLink, percentEncode } from "../src/lib/links";
import { modelEventFor, settingsEventFor } from "../src/lib/server-events";
import { serverKey } from "../src/lib/base";

const BASE = "https://h.example/locate64/";

function memory() {
  const map = new Map<string, string>();
  return { getItem: (k: string) => map.get(k) ?? null, setItem: (k: string, v: string) => void map.set(k, v), removeItem: (k: string) => void map.delete(k) };
}

/** A model that answers each event with the commands queued for it. */
function fakeModel(script: (event: any) => any[] = () => [], claims = false) {
  const events: any[] = [];
  return {
    events,
    dispatch(json: string) {
      const event = JSON.parse(json);
      events.push(event);
      return JSON.stringify(script(event));
    },
    view: () => JSON.stringify({ query: "", suggestions: [], history: null, focus: "Query", sidebar: { groups: [] } }),
    claims_key: () => claims,
  };
}

function setup(script?: (e: any) => any[], overrides: Partial<HostDeps> = {}) {
  const model = fakeModel(script);
  const timers: { fn: () => void; ms: number }[] = [];
  const fetchCalls: { url: string; init?: RequestInit }[] = [];
  const written: string[] = [];
  const downloads: [string, string][] = [];
  const deps: HostDeps = {
    fetch: (async (url: string, init?: RequestInit) => {
      fetchCalls.push({ url, init });
      return new Response(JSON.stringify({ id: 7 }), { status: 200, headers: { "content-type": "application/json" } });
    }) as unknown as typeof fetch,
    base: BASE,
    state: new LocalState(memory(), "/locate64/"),
    clipboard: { copy: async (t) => (written.push(t), true) },
    download: (url, name) => void downloads.push([url, name]),
    setTimeout: (fn, ms) => {
      timers.push({ fn, ms });
      return timers.length;
    },
    clearTimeout: () => {},
    now: () => 1_700_000_000,
    onView: vi.fn(),
    onNotice: vi.fn(),
    onLanguage: vi.fn(),
    onSignedOut: vi.fn(),
    navigate: vi.fn(),
    ...overrides,
  };
  return { host: new Host(model, deps), model, deps, timers, fetchCalls, written, downloads };
}

/** An event stream that stays in the test's hands: `fail()` is a refused stream (the source is closed for good). */
function fakeStreams() {
  const sources: { readyState: number; close(): void; addEventListener(name: string, l: () => void): void; listeners: Map<string, () => void> }[] = [];
  return {
    eventSource: (() => {
      const source = {
        readyState: 2,
        close() {},
        listeners: new Map<string, () => void>(),
        addEventListener(name: string, l: () => void) {
          this.listeners.set(name, l);
        },
      };
      sources.push(source);
      return source;
    }) as unknown as HostDeps["eventSource"],
    fail: () => sources[0]!.listeners.get("error")!(),
  };
}

const flush = () => new Promise((r) => setTimeout(r, 0));

describe("Host commands", () => {
  it("answers a scheduled timer with the matching event after the delay", () => {
    const t = setup((e) => (e === "Opened" ? [{ ScheduleDebounce: { generation: 4, delay_ms: 150 } }, { ScheduleServerPause: { generation: 4, delay_ms: 400 } }] : []));
    t.host.send("Opened");
    expect(t.timers.map((x) => x.ms)).toEqual([150, 400]);
    t.timers.forEach((x) => x.fn());
    expect(t.model.events.slice(1)).toEqual([{ DebounceElapsed: { generation: 4 } }, { ServerPauseElapsed: { generation: 4 } }]);
  });

  it("answers ScheduleWork with a WorkTick once the waiting input is done, and draws only ticks that changed the rows", () => {
    const t = setup((e) => (e === "Opened" ? [{ ScheduleWork: {} }] : []));
    let changed = false;
    (t.model as any).workChangedRows = () => changed;
    t.host.send("Opened");
    expect(t.timers.map((x) => x.ms)).toEqual([0]);
    const drawn = (t.deps.onView as any).mock.calls.length;
    t.timers[0].fn();
    expect(t.model.events.at(-1)).toBe("WorkTick");
    expect((t.deps.onView as any).mock.calls.length).toBe(drawn);
    changed = true;
    t.host.send("WorkTick");
    expect((t.deps.onView as any).mock.calls.length).toBe(drawn + 1);
  });

  it("publishes the view once after a send, including events the commands caused", () => {
    const t = setup((e) => (e === "Opened" ? [{ LoadViewSettings: { database: "media" } }] : []));
    t.host.send("Opened");
    expect(t.model.events[1]).toEqual({ ViewSettingsLoaded: { database: "media", settings: null } });
    expect(t.deps.onView).toHaveBeenCalledTimes(1);
  });

  it("persists view settings and loads them back in the wire shape", () => {
    const settings = { view: "list", optional_columns: [], sort: "ranked", preview_open: false, preview_width: 360, thumbnail_size: 128 };
    const t = setup((e) => (e === "Opened" ? [{ PersistViewSettings: { database: "media", settings } }, { LoadViewSettings: { database: "media" } }] : []));
    t.host.send("Opened");
    expect(t.model.events[1]).toEqual({ ViewSettingsLoaded: { database: "media", settings } });
  });

  it("saves a local Saved search in storage and confirms it", () => {
    const search = { name: "Pics", store: "Local", query: "ext:jpg", view_settings: {}, id: null };
    const t = setup((e) => (e === "Opened" ? [{ SaveSearch: { search } }] : []));
    t.host.send("Opened");
    expect(t.deps.state.localSavedSearches().searches).toHaveLength(1);
    expect(t.model.events[1]).toEqual({ SaveSearchStored: { key: { store: "Local", name: "Pics", id: null }, id: null } });
  });

  it("creates an account Saved search with POST and reports the new id", async () => {
    const store = { Account: { server: "https://h.example/locate64" } };
    const search = { name: "Pics", store, query: "ext:jpg", view_settings: { view: "list" }, id: null };
    const t = setup((e) => (e === "Opened" ? [{ SaveSearch: { search } }] : []));
    t.host.send("Opened");
    await flush();
    expect(t.fetchCalls[0]!.url).toBe(`${BASE}api/v1/saved-searches`);
    expect(t.fetchCalls[0]!.init!.method).toBe("POST");
    expect(JSON.parse(t.fetchCalls[0]!.init!.body as string)).toEqual({ name: "Pics", query: "ext:jpg", view_settings: { view: "list" } });
    expect(t.model.events[1]).toEqual({ SaveSearchStored: { key: { store, name: "Pics", id: null }, id: 7 } });
  });

  it("updates an existing account Saved search with PUT and reports a failure", async () => {
    const store = { Account: { server: "s" } };
    const search = { name: "Pics", store, query: "q", view_settings: {}, id: 5 };
    const t = setup((e) => (e === "Opened" ? [{ SaveSearch: { search } }] : []), {
      fetch: (async () => new Response("{}", { status: 500 })) as unknown as typeof fetch,
    });
    t.host.send("Opened");
    await flush();
    expect(t.model.events[1]).toEqual({ SaveSearchFailed: { key: { store, name: "Pics", id: 5 } } });
  });

  const target = (source: string, published_path: string) => ({ source, published_path, server: null, path: published_path });
  const copyLinks = async (targets: any[], overrides: Partial<HostDeps> = {}) => {
    const t = setup((e) => (e === "Opened" ? [{ CopyLink: { targets } }] : []), overrides);
    t.host.send("Opened");
    await flush();
    return t.written;
  };

  it("copies a Hit link on the browser's address and base path when there is no Public URL", async () => {
    expect(await copyLinks([target("media", "/a b/é.txt")])).toEqual([
      "https://h.example/locate64/open?db=media&path=%2Fa%20b%2F%C3%A9.txt",
    ]);
    expect(await copyLinks([target("media", "/a.txt")], { publicUrl: () => null })).toEqual([
      "https://h.example/locate64/open?db=media&path=%2Fa.txt",
    ]);
  });

  it("copies a Hit link on the Public URL, whatever the browser's address is", async () => {
    expect(await copyLinks([target("media", "/a.txt")], { publicUrl: () => "https://files.example/nas" })).toEqual([
      "https://files.example/nas/open?db=media&path=%2Fa.txt",
    ]);
  });

  it("copies several Hit links one per line, with awkward characters encoded", async () => {
    const written = await copyLinks([target("My DB&x", "/a&b=c?#%/ü +.txt"), target("media", "/b.txt")]);
    expect(written).toEqual([
      "https://h.example/locate64/open?db=My%20DB%26x&path=%2Fa%26b%3Dc%3F%23%25%2F%C3%BC%20%2B.txt\n" +
        "https://h.example/locate64/open?db=media&path=%2Fb.txt",
    ]);
  });

  it("copies paths as text", async () => {
    const t = setup((e) => (e === "Opened" ? [{ CopyToClipboard: { text: "/a b/é.txt" } }] : []));
    t.host.send("Opened");
    await flush();
    expect(t.written).toEqual(["/a b/é.txt"]);
  });

  it("hands every copy to the clipboard dependency and leaves notices alone", async () => {
    const t = setup((e) => (e === "Opened" ? [{ CopyToClipboard: { text: "/a" } }] : []));
    t.host.send("Opened");
    await flush();
    expect(t.written).toEqual(["/a"]);
    expect(t.deps.onNotice).not.toHaveBeenCalled();
  });

  it("opens a Web link in a new window with no opener, and only http(s) addresses", () => {
    const opened = vi.spyOn(window, "open").mockReturnValue(null);
    try {
      const t = setup((e) =>
        e === "Opened"
          ? [{ OpenUrl: { url: "https://files.example/a%20b.txt" } }, { OpenUrl: { url: "javascript:alert(1)" } }, { OpenUrl: { url: "not a url" } }]
          : [],
      );
      t.host.send("Opened");
      expect(opened.mock.calls).toEqual([["https://files.example/a%20b.txt", "_blank", "noopener"]]);
    } finally {
      opened.mockRestore();
    }
  });

  it("tells the page which folder to add an own Web link for", () => {
    const onAddWebLink = vi.fn();
    const t = setup((e) => (e === "Opened" ? [{ AddWebLink: { server: "https://h.example/locate64", published_path: "/media/pics" } }] : []), { onAddWebLink });
    t.host.send("Opened");
    expect(onAddWebLink).toHaveBeenCalledExactlyOnceWith("https://h.example/locate64", "/media/pics");
  });

  it("downloads each target from the content endpoint below the base", () => {
    const targets = [{ source: "my media", published_path: "/a/b c.txt", server: null, path: "/a/b c.txt" }];
    const t = setup((e) => (e === "Opened" ? [{ Download: { targets } }] : []));
    t.host.send("Opened");
    expect(t.downloads).toEqual([[`${BASE}api/v1/databases/my%20media/content?path=%2Fa%2Fb%20c.txt&download=1`, "b c.txt"]]);
  });

  it("starts a Server search and cancels it through the AbortController", async () => {
    let signal: AbortSignal | undefined;
    const t = setup(
      (e) =>
        e === "Opened"
          ? [{ StartServerSearch: { generation: 2, source: "media", query: "q", order: "ranked", time_zone: "Asia/Tokyo" } }]
          : e === "Cancel"
            ? [{ CancelServerSearch: { generation: 2, source: "media" } }]
            : [],
      {
        fetch: ((_u: string, init: RequestInit) => {
          signal = init.signal as AbortSignal;
          return new Promise(() => {});
        }) as unknown as typeof fetch,
      },
    );
    t.host.send("Opened");
    expect(signal!.aborted).toBe(false);
    t.host.send("Cancel");
    expect(signal!.aborted).toBe(true);
  });

  it("falls back to the host's own time zone when the model sends none", async () => {
    let body = "";
    const model = fakeModel((e) => (e === "Opened" ? [{ StartServerSearch: { generation: 1, source: "m", query: "q", order: "ranked", time_zone: null } }] : []));
    const t = setup(undefined, {
      fetch: (async (_u: string, init: RequestInit) => {
        body = init.body as string;
        return new Response("{}", { status: 400 });
      }) as unknown as typeof fetch,
    });
    const host = new Host(model, t.deps, "Europe/Paris");
    host.send("Opened");
    await flush();
    expect(JSON.parse(body).time_zone).toBe("Europe/Paris");
  });

  it("starts and stops Updates through the admin API", async () => {
    const t = setup((e) => (e === "Opened" ? [{ StartUpdate: { source: "media" } }, { StopUpdate: { source: "media" } }] : []));
    t.host.send("Opened");
    await flush();
    expect(t.fetchCalls.map((c) => [c.init!.method, c.url])).toEqual([
      ["POST", `${BASE}api/v1/admin/databases/media/update`],
      ["DELETE", `${BASE}api/v1/admin/databases/media/update`],
    ]);
  });

  it("treats a start the Server refuses as a failed Update, and ignores a failed Stop", async () => {
    const t = setup((e) => (e === "Opened" ? [{ StartUpdate: { source: "media" } }, { StopUpdate: { source: "media" } }] : []), {
      fetch: (async () => new Response("{}", { status: 409 })) as unknown as typeof fetch,
    });
    t.host.send("Opened");
    await flush();
    expect(t.model.events.slice(1)).toEqual([{ UpdateFinished: { source: "media", outcome: "Failed", now: 1_700_000_000 } }]);
    expect(t.deps.onNotice).not.toHaveBeenCalled();
  });

  it("applies a language choice but leaves storing it to Settings", () => {
    const t = setup((e) => (e === "Opened" ? [{ SetLanguage: { language: "de" } }] : []));
    t.host.send("Opened");
    expect(t.deps.onLanguage).toHaveBeenCalledWith("de");
    expect(t.deps.state.language()).toBeNull();
  });

  it("writes the History the model says to keep, whole", () => {
    const t = setup((e) => (e === "Opened" ? [{ AppendHistory: { query: "b" } }, { StoreHistory: { entries: ["b", "a"] } }] : []));
    t.host.send("Opened");
    expect(t.deps.state.history()).toEqual(["b", "a"]);
  });

  it("signs out through the session endpoint", async () => {
    const t = setup((e) => (e === "Opened" ? [{ UserMenuAction: { item: "SignOut", server: null } }] : []));
    t.host.send("Opened");
    await flush();
    expect(t.fetchCalls[0]!.init!.method).toBe("DELETE");
    expect(t.fetchCalls[0]!.url).toBe(`${BASE}api/v1/session`);
    expect(t.deps.onSignedOut).toHaveBeenCalled();
  });

  it("deletes what the User stored locally on an explicit sign-out, before the page signs out", async () => {
    const order: string[] = [];
    const wipe = vi.fn(async () => void order.push("wiped"));
    const t = setup((e) => (e === "Opened" ? [{ UserMenuAction: { item: "SignOut", server: null } }] : []), {
      local: () => ({ handle: () => false, restoreKept: async () => {}, wipe, close: () => {} }),
      onSignedOut: vi.fn(() => void order.push("signed-out")),
    });
    t.host.send("Opened");
    await flush();
    expect(order).toEqual(["wiped", "signed-out"]);
  });

  it("signs out even when the local data cannot be deleted, and says so", async () => {
    const t = setup((e) => (e === "Opened" ? [{ UserMenuAction: { item: "SignOut", server: null } }] : []), {
      local: () => ({ handle: () => false, restoreKept: async () => {}, wipe: () => Promise.reject(new Error("wipe-timeout")), close: () => {} }),
    });
    t.host.send("Opened");
    await flush();
    expect(t.deps.onNotice).toHaveBeenCalledWith({ id: "local-data-not-deleted", args: {} });
    expect(t.deps.onSignedOut).toHaveBeenCalled();
  });

  it("keeps the local data when the session simply ends (a 401), and closes the controller", async () => {
    const wipe = vi.fn(async () => {});
    const close = vi.fn();
    const t = setup(() => [], {
      fetch: (async () => new Response("", { status: 401 })) as unknown as typeof fetch,
      local: () => ({ handle: () => false, restoreKept: async () => {}, wipe, close }),
    });
    t.host.start({ admin: false, username: "alice" });
    await flush();
    expect(t.deps.onSignedOut).toHaveBeenCalled();
    expect(wipe).not.toHaveBeenCalled();
    expect(close).toHaveBeenCalled();
  });

  it("hands the sync and local-search commands to the local controller, with a way to answer the model", () => {
    const handled: unknown[] = [];
    let answer!: (e: unknown) => void;
    const t = setup((e) => (e === "Opened" ? [{ SyncSource: { source: "home", trigger: "Manual" } }] : []), {
      local: (send) => {
        answer = send as never;
        return { handle: (c) => (handled.push(c), true), restoreKept: async () => {}, wipe: async () => {}, close: () => {} };
      },
    });
    t.host.send("Opened");
    expect(handled).toEqual([{ SyncSource: { source: "home", trigger: "Manual" } }]);
    answer({ SyncFinished: { source: "home" } });
    expect(t.model.events.at(-1)).toEqual({ SyncFinished: { source: "home" } });
  });

  it("opens the Settings dialog for the User menu's Account and Saved searches items, and says so when it cannot", () => {
    const onOpenSettings = vi.fn();
    const t = setup(
      (e) =>
        e === "Opened"
          ? [{ OpenSettings: { category: "Account" } }, { UserMenuAction: { item: "AccountSavedSearches", server: null } }]
          : [],
      { onOpenSettings },
    );
    t.host.send("Opened");
    expect(onOpenSettings.mock.calls).toEqual([["Account"], ["Account"]]);
    const bare = setup((e) => (e === "Opened" ? [{ OpenSettings: { category: "Account" } }] : []));
    bare.host.send("Opened");
    expect(bare.deps.onNotice).toHaveBeenCalledWith({ id: "user-menu-unavailable", args: {} });
  });

  it("shows the sign-in form when the Guest's Sign in opens the SignIn category", () => {
    const onSignIn = vi.fn();
    const t = setup((e) => (e === "Opened" ? [{ OpenSettings: { category: "SignIn" } }] : []), { onSignIn });
    t.host.send("Opened");
    expect(onSignIn).toHaveBeenCalledTimes(1);
  });

  it("opens the Settings dialog on the first category for a bare request, whoever asks (Tools, the gear, Ctrl+,)", () => {
    const events = (e: unknown) => (e === "SidebarToggled" ? [{ OpenSettings: { category: null } }] : []);
    const onSignIn = vi.fn();
    const guest = setup(events, { onSignIn, onOpenSettings: vi.fn() });
    guest.host.start({ admin: false, guest: true });
    guest.host.send("SidebarToggled");
    expect(onSignIn).not.toHaveBeenCalled();
    expect(guest.deps.onOpenSettings).toHaveBeenCalledWith(null);
    const onOpenSettings = vi.fn();
    const user = setup(events, { onSignIn: vi.fn(), onOpenSettings });
    user.host.start({ admin: false, username: "alice" });
    user.host.send("SidebarToggled");
    expect(onOpenSettings).toHaveBeenCalledWith(null);
  });

  it("opens the add-folder wizard for the Server the model names, and says so when the page cannot", () => {
    const onOpenAddFolder = vi.fn();
    const events = (e: unknown) => (e === "SidebarToggled" ? [{ OpenAddFolder: { server: "https://h.example" } }] : []);
    const t = setup(events, { onOpenAddFolder });
    t.host.send("SidebarToggled");
    expect(onOpenAddFolder).toHaveBeenCalledWith("https://h.example");
    const without = setup(events);
    without.host.send("SidebarToggled");
    expect(without.deps.onNotice).toHaveBeenCalledWith({ id: "user-menu-unavailable", args: {} });
  });

  it("tells the model when the Server refuses a Hit's content for its Preview, and not when the request was dropped", async () => {
    const row = { source: "media", hit: { path: "/pics/a.jpg" } } as never;
    const refuse = () => new Response(JSON.stringify({ code: "no_content_permission" }), { status: 403 });
    const t = setup(undefined, { fetch: (async () => refuse()) as unknown as typeof fetch });
    expect(await t.host.loadPreview(row, new AbortController().signal)).toEqual({ kind: "none", reason: "no_content_permission" });
    expect(t.model.events).toEqual([{ ContentRefused: { source: "media", published_path: "/pics/a.jpg" } }]);
    const dropped = setup(undefined, { fetch: (async () => refuse()) as unknown as typeof fetch });
    const gone = new AbortController();
    gone.abort();
    await dropped.host.loadPreview(row, gone.signal);
    expect(dropped.model.events).toEqual([]);
  });

  it("loads local History and Saved searches and account ones when it starts", async () => {
    const store = memory();
    const state = new LocalState(store, "/locate64/");
    state.saveHistory(["old"]);
    const t = setup(undefined, {
      state,
      fetch: (async () => new Response(JSON.stringify([{ id: 1, name: "A", query: "q", view_settings: {} }]), { status: 200 })) as unknown as typeof fetch,
    });
    t.host.start({ admin: true });
    await flush();
    const names = t.model.events.map((e) => (typeof e === "string" ? e : Object.keys(e)[0]));
    expect(names).toEqual(["Opened", "HistoryLoaded", "SavedSearchesLoaded", "RemapRulesChanged", "ServerAdminChanged", "SavedSearchesLoaded"]);
    expect(t.model.events[1]).toEqual({ HistoryLoaded: ["old"] });
    expect(t.model.events[5].SavedSearchesLoaded.store).toEqual({ Account: { server: "https://h.example/locate64" } });
    expect(t.model.events[5].SavedSearchesLoaded.searches[0].store).toEqual({ Account: { server: "https://h.example/locate64" } });
  });

  it("tells the model the Remap rules Settings stored, at start", () => {
    const state = new LocalState(memory(), "/locate64/");
    state.saveRemapRules("https://h.example/locate64", [{ from: "/media", to: "/mnt/media" }]);
    const t = setup(undefined, { state });
    t.host.start({ admin: false });
    expect(t.model.events).toContainEqual({
      RemapRulesChanged: { server: "https://h.example/locate64", rules: [{ from: "/media", to: "/mnt/media" }] },
    });
  });

  it("turns Server events into model events", () => {
    const listeners = new Map<string, (e: { data: string }) => void>();
    const t = setup(undefined, {
      eventSource: (url) => {
        expect(url).toBe(`${BASE}api/v1/events`);
        return { addEventListener: (n, l) => void listeners.set(n, l), close: () => {} };
      },
    });
    t.host.start({ admin: false });
    listeners.get("index_updated")!({ data: JSON.stringify({ database: "media", index_version: 3 }) });
    expect(t.model.events.at(-1)).toEqual({ IndexUpdated: { source: "media" } });
  });
});

describe("Host robustness", () => {
  it("reports skipped Saved searches to the model", () => {
    const store = memory();
    store.setItem("locate64:/locate64/:saved-searches", JSON.stringify([{ name: "ok", query: "q" }, 7]));
    const t = setup(undefined, { state: new LocalState(store, "/locate64/") });
    t.host.start({ admin: false });
    const loaded = t.model.events.find((e) => e.SavedSearchesLoaded?.store === "Local");
    expect(loaded.SavedSearchesLoaded.skipped).toBe(1);
    expect(loaded.SavedSearchesLoaded.searches).toHaveLength(1);
  });

  it("survives a model that refuses an event", () => {
    const model = {
      dispatch: () => {
        throw new Error("event: invalid type");
      },
      view: () => JSON.stringify({ query: "" }),
      claims_key: () => false,
    };
    const t = setup();
    const host = new Host(model, t.deps);
    expect(() => host.send({ ViewSettingsLoaded: { database: "x", settings: "junk" } })).not.toThrow();
    expect(t.deps.onNotice).toHaveBeenCalledWith({ id: "ui-state-error", args: {} });
    expect(t.deps.onView).toHaveBeenCalled();
  });

  it("does nothing after close: no events, no view, no timers", async () => {
    const t = setup((e) => (e === "Opened" ? [{ ScheduleDebounce: { generation: 1, delay_ms: 5 } }] : []));
    t.host.send("Opened");
    t.host.close();
    t.timers.forEach((x) => x.fn());
    t.host.send("Opened");
    expect(t.model.events).toEqual(["Opened"]);
    expect(t.deps.onView).toHaveBeenCalledTimes(1);
  });

  it("starts over when the Server says events were lost", () => {
    const listeners = new Map<string, (e: { data: string }) => void>();
    const onResync = vi.fn();
    const t = setup(undefined, {
      onResync,
      eventSource: () => ({ addEventListener: (n, l) => void listeners.set(n, l), close: () => {} }),
    });
    t.host.start({ admin: false });
    listeners.get("resync")!({ data: "{}" });
    expect(onResync).toHaveBeenCalledWith("");
  });

  it("tells the page when the event stream opens again, not at the first open", () => {
    const listeners = new Map<string, (e: { data: string }) => void>();
    const onEventsReopened = vi.fn();
    const t = setup(undefined, {
      onEventsReopened,
      eventSource: () => ({ addEventListener: (n, l) => void listeners.set(n, l), close: () => {} }),
    });
    t.host.start({ admin: false });
    listeners.get("open")!({ data: "" });
    expect(onEventsReopened).not.toHaveBeenCalled();
    listeners.get("open")!({ data: "" });
    expect(onEventsReopened).toHaveBeenCalledTimes(1);
  });

  describe("config_changed", () => {
    function listing(names: string[], guest = false, extra: Partial<HostDeps> = {}, content: (name: string) => boolean = () => true) {
      const listeners = new Map<string, (e: { data: string }) => void>();
      const urls: string[] = [];
      const onServerEvent = vi.fn();
      const t = setup(undefined, {
        onServerEvent,
        fetch: (async (url: string) => {
          urls.push(url);
          const body = url.endsWith("api/v1/databases") ? names.map((name) => ({ name, content: content(name) })) : [];
          return new Response(JSON.stringify(body), { status: 200, headers: { "content-type": "application/json" } });
        }) as unknown as typeof fetch,
        eventSource: () => ({ addEventListener: (n, l) => void listeners.set(n, l), close: () => {} }),
        ...extra,
      });
      t.host.start({ admin: false, guest });
      return { t, listeners, urls, onServerEvent };
    }

    it("lists the Databases again and tells the model the new list", async () => {
      const { t, listeners, urls } = listing(["media", "photos"]);
      urls.length = 0;
      listeners.get("config_changed")!({ data: JSON.stringify({ part: "databases", database: "photos" }) });
      await flush();
      expect(urls).toEqual([`${BASE}api/v1/databases`]);
      expect(t.model.events).toContainEqual({
        ServerDatabasesChanged: {
          server: serverKey(BASE),
          guest: false,
          databases: [
            { id: "media", display_name: "media" },
            { id: "photos", display_name: "photos" },
          ],
        },
      });
    });

    it("tells the model about a Database the window did not open with, and counts its content Permission", async () => {
      const { t, listeners } = listing(["media", "photos"], false, { databases: ["media"], contentPermission: false }, (name) => name === "photos");
      await flush();
      expect(t.model.events).not.toContainEqual({ ContentPermissionChanged: true });
      listeners.get("config_changed")!({ data: JSON.stringify({ part: "databases", database: "photos" }) });
      await flush();
      expect(t.model.events).toContainEqual({
        ServerDatabasesChanged: {
          server: serverKey(BASE),
          guest: false,
          databases: [
            { id: "media", display_name: "media" },
            { id: "photos", display_name: "photos" },
          ],
        },
      });
      expect(t.model.events).toContainEqual({ ContentPermissionChanged: true });
    });

    it("says the list is the Guest's when the window is", async () => {
      const { t, listeners } = listing(["media"], true);
      listeners.get("config_changed")!({ data: JSON.stringify({ part: "databases" }) });
      await flush();
      expect(t.model.events).toContainEqual({
        ServerDatabasesChanged: { server: serverKey(BASE), guest: true, databases: [{ id: "media", display_name: "media" }] },
      });
    });

    it("leaves the Databases alone for the other parts, and passes every change on", async () => {
      const { t, listeners, urls, onServerEvent } = listing(["media"]);
      urls.length = 0;
      listeners.get("config_changed")!({ data: JSON.stringify({ part: "web_links" }) });
      await flush();
      expect(urls).toEqual([]);
      expect(t.model.events.some((e) => typeof e === "object" && "ServerDatabasesChanged" in e)).toBe(false);
      expect(onServerEvent).toHaveBeenCalledWith("config_changed", { part: "web_links" }, 1_700_000_000);
    });

    it("keeps the list it has when the read fails", async () => {
      const listeners = new Map<string, (e: { data: string }) => void>();
      const t = setup(undefined, {
        fetch: (async () => new Response("", { status: 500 })) as unknown as typeof fetch,
        eventSource: () => ({ addEventListener: (n, l) => void listeners.set(n, l), close: () => {} }),
      });
      t.host.start({ admin: false });
      listeners.get("config_changed")!({ data: JSON.stringify({ part: "databases" }) });
      await flush();
      expect(t.model.events.some((e) => typeof e === "object" && "ServerDatabasesChanged" in e)).toBe(false);
    });
  });

  describe("Admin rights and account Saved searches follow changes", () => {
    const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
    function live(opts: {
      admin: boolean;
      guest?: boolean;
      isAdmin: () => boolean;
      searches?: () => unknown[] | Promise<Response>;
      searchesStatus?: () => number;
      script?: (e: any) => any[];
    }) {
      const listeners = new Map<string, (e: { data: string }) => void>();
      const urls: string[] = [];
      let again = () => {};
      const onAdminChanged = vi.fn();
      const t = setup(opts.script, {
        onAdminChanged,
        watchVisible: (cb: () => void) => ((again = cb), () => {}),
        eventSource: () => ({ addEventListener: (n, l) => void listeners.set(n, l), close: () => {} }),
        fetch: (async (url: string) => {
          urls.push(url);
          if (url.endsWith("api/v1/user")) return json({ username: "a", is_admin: opts.isAdmin(), guest: false });
          if (url.endsWith("api/v1/saved-searches")) {
            const status = opts.searchesStatus?.() ?? 200;
            if (status !== 200) return new Response("", { status });
            const answer = opts.searches?.() ?? [];
            return answer instanceof Promise ? answer : json(answer);
          }
          return json([]);
        }) as unknown as typeof fetch,
      });
      t.host.start({ admin: opts.admin, guest: opts.guest, username: opts.guest ? null : "a" });
      const adminEvents = () => t.model.events.filter((e) => e.ServerAdminChanged !== undefined);
      return { t, listeners, urls, onAdminChanged, adminEvents, visible: async () => (again(), await flush(), await flush()) };
    }
    const settle = async () => (await flush(), await flush());

    it("an Admin granted elsewhere is told to both models when the page is seen again", async () => {
      let isAdmin = false;
      const l = live({ admin: false, isAdmin: () => isAdmin });
      expect(l.adminEvents()).toHaveLength(1); // the one at the start
      await l.visible();
      expect(l.adminEvents()).toHaveLength(1); // unchanged: nothing new
      expect(l.onAdminChanged).not.toHaveBeenCalled();
      isAdmin = true;
      await l.visible();
      expect(l.adminEvents().at(-1)).toEqual({ ServerAdminChanged: { server: serverKey(BASE), admin: true } });
      expect(l.onAdminChanged).toHaveBeenCalledWith(true);
    });

    it("an Admin revoked elsewhere is told, once", async () => {
      let isAdmin = true;
      const l = live({ admin: true, isAdmin: () => isAdmin });
      isAdmin = false;
      await l.visible();
      await l.visible();
      expect(l.adminEvents().at(-1)).toEqual({ ServerAdminChanged: { server: serverKey(BASE), admin: false } });
      expect(l.onAdminChanged).toHaveBeenCalledTimes(1);
      expect(l.onAdminChanged).toHaveBeenCalledWith(false);
    });

    it("a change of the Users asks who the Server sees now", async () => {
      let isAdmin = true;
      const l = live({ admin: true, isAdmin: () => isAdmin });
      l.urls.length = 0;
      isAdmin = false;
      l.listeners.get("config_changed")!({ data: JSON.stringify({ part: "users" }) });
      await settle();
      expect(l.urls).toContain(`${BASE}api/v1/user`);
      expect(l.onAdminChanged).toHaveBeenCalledWith(false);
    });

    /** The search-window model as the real one answers `ServerSavedSearchesChanged`: the load command. */
    const asksAgain = (e: any) => (e.ServerSavedSearchesChanged ? [{ LoadAccountSavedSearches: { server: e.ServerSavedSearchesChanged.server } }] : []);
    const accountLoads = (l: ReturnType<typeof live>) => l.t.model.events.filter((e) => e.SavedSearchesLoaded?.store?.Account !== undefined);

    it("an account Saved search added elsewhere shows without a reload", async () => {
      const saved = { id: 3, name: "new", query: "x", view_settings: {}, created: 1, updated: 1 };
      let list: unknown[] = [];
      const l = live({ admin: false, isAdmin: () => false, searches: () => list, script: asksAgain });
      await settle();
      list = [saved];
      l.listeners.get("config_changed")!({ data: JSON.stringify({ part: "saved_searches" }) });
      await settle();
      expect(l.t.model.events).toContainEqual({ ServerSavedSearchesChanged: { server: serverKey(BASE) } });
      const loaded = accountLoads(l);
      expect(loaded).toHaveLength(2);
      expect(loaded.at(-1).SavedSearchesLoaded.searches.map((s: { id: number }) => s.id)).toEqual([3]);
    });

    it("does nothing the model does not ask for (the Guest)", async () => {
      const l = live({ admin: false, guest: true, isAdmin: () => false });
      l.urls.length = 0;
      l.listeners.get("config_changed")!({ data: JSON.stringify({ part: "saved_searches" }) });
      await settle();
      expect(l.urls).toEqual([]);
    });

    it("keeps the list it has when a re-read fails", async () => {
      let fail = false;
      const l = live({ admin: false, isAdmin: () => false, script: asksAgain, searchesStatus: () => (fail ? 500 : 200) });
      await settle();
      fail = true;
      l.listeners.get("config_changed")!({ data: JSON.stringify({ part: "saved_searches" }) });
      await settle();
      expect(accountLoads(l)).toHaveLength(1); // the start's; the failed re-read says nothing
    });

    it("delivers the start's answer when the re-read that overtook it fails", async () => {
      const waiting: ((r: Response) => void)[] = [];
      const l = live({ admin: false, isAdmin: () => false, script: asksAgain, searches: () => new Promise<Response>((r) => waiting.push(r)) as any });
      await settle();
      l.listeners.get("config_changed")!({ data: JSON.stringify({ part: "saved_searches" }) });
      await settle();
      waiting[1]!(new Response("", { status: 500 })); // the newer read fails first
      await settle();
      waiting[0]!(new Response(JSON.stringify([{ id: 1, name: "s1", query: "x", view_settings: {} }]), { status: 200 }));
      await settle();
      const loaded = accountLoads(l);
      expect(loaded).toHaveLength(1);
      expect(loaded[0].SavedSearchesLoaded.searches.map((s: { id: number }) => s.id)).toEqual([1]);
    });

    it("drops an older answer that lands after a newer one", async () => {
      const waiting: ((r: Response) => void)[] = [];
      const l = live({ admin: false, isAdmin: () => false, script: asksAgain, searches: () => new Promise<Response>((r) => waiting.push(r)) as any });
      await settle();
      expect(waiting).toHaveLength(1); // the start's read
      const named = (id: number) => json([{ id, name: `s${id}`, query: "x", view_settings: {} }]);
      l.listeners.get("config_changed")!({ data: JSON.stringify({ part: "saved_searches" }) });
      await settle();
      expect(waiting).toHaveLength(2);
      waiting[1]!(named(2)); // the newer read answers first
      await settle();
      waiting[0]!(named(1)); // the older lands last
      await settle();
      const loaded = accountLoads(l);
      expect(loaded).toHaveLength(1);
      expect(loaded[0].SavedSearchesLoaded.searches.map((s: { id: number }) => s.id)).toEqual([2]);
    });
  });

  function refusedStream(overrides: Partial<HostDeps> = {}) {
    const streams: Map<string, (e: { data: string }) => void>[] = [];
    const t = setup(undefined, {
      eventSource: () => {
        const listeners = new Map<string, (e: { data: string }) => void>();
        streams.push(listeners);
        return { readyState: 2, addEventListener: (n, l) => void listeners.set(n, l), close: () => {} };
      },
      onNoticeEnd: vi.fn(),
      ...overrides,
    });
    return { t, streams };
  }

  it("says so once when the event stream is refused, and retries with growing pauses up to a cap", async () => {
    const { t, streams } = refusedStream();
    t.host.start({ admin: false });
    const delays: number[] = [];
    for (let i = 0; i < 8; i++) {
      streams.at(-1)!.get("error")!({ data: "" });
      const retry = t.timers.at(-1)!;
      delays.push(retry.ms);
      retry.fn();
      await flush();
    }
    expect(delays).toEqual([2000, 4000, 8000, 16000, 32000, 60000, 60000, 60000]);
    expect(streams).toHaveLength(9);
    const failed = (t.deps.onNotice as any).mock.calls.filter(([m]: any) => m.id === "ui-events-failed");
    expect(failed).toHaveLength(1);
    expect(failed[0][0].args).toEqual({});
  });

  it("takes the notice down and starts over on the pauses when the stream is back", async () => {
    const { t, streams } = refusedStream();
    t.host.start({ admin: false });
    streams[0]!.get("error")!({ data: "" });
    t.timers.at(-1)!.fn();
    await flush();
    streams[1]!.get("open")!({ data: "" });
    expect(t.deps.onNoticeEnd).toHaveBeenCalledWith("ui-events-failed");
    streams[1]!.get("error")!({ data: "" });
    expect(t.timers.at(-1)!.ms).toBe(2000);
  });

  it("checks the session before retrying the stream: a 401 means signed out", async () => {
    const urls: string[] = [];
    const { t, streams } = refusedStream({
      fetch: (async (url: string) => {
        urls.push(url);
        return new Response("{}", { status: url.endsWith("api/v1/user") ? 401 : 200 });
      }) as unknown as typeof fetch,
    });
    t.host.start({ admin: false });
    streams[0]!.get("error")!({ data: "" });
    t.timers.at(-1)!.fn();
    await flush();
    expect(urls).toContain(`${BASE}api/v1/user`);
    expect(t.deps.onSignedOut).toHaveBeenCalledTimes(1);
    expect(streams).toHaveLength(1);
  });

  describe("the content Permission follows the Access rules while the window is open", () => {
    const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
    /** A Server whose Databases list is `databases()`; `who` answers the principal check. */
    const server = (databases: () => Response | Promise<Response>, who: () => Response = () => json({ username: "a" })) => {
      const reads: string[] = [];
      const fetcher = (async (url: string) => {
        if (url.endsWith("api/v1/user")) return who();
        if (url.endsWith("api/v1/databases")) {
          reads.push(url);
          return databases();
        }
        return new Response("[]", { status: 200 });
      }) as unknown as typeof fetch;
      return { fetcher, reads };
    };
    const visibleAgain = (databases: () => Response | Promise<Response>, contentPermission = false, extra: Partial<HostDeps> = {}) => {
      let again = () => {};
      const s = server(databases);
      const t = setup(undefined, {
        fetch: s.fetcher,
        contentPermission,
        databases: ["m", "d"],
        watchVisible: (cb: () => void) => ((again = cb), () => {}),
        ...extra,
      });
      t.host.start({ admin: false, username: "a" });
      return { t, reads: s.reads, check: () => again(), again: async () => (again(), await flush(), await flush()) };
    };
    const changes = (t: ReturnType<typeof setup>) => t.model.events.filter((e) => e.ContentPermissionChanged !== undefined);

    it("tells the model a grant, when the same principal comes back and the list now says content", async () => {
      const { t, again } = visibleAgain(() => json([{ name: "m", content: false }, { name: "d", content: true }]));
      await again();
      expect(changes(t)).toEqual([{ ContentPermissionChanged: true }]);
    });

    it("ignores a grant on a Database the window does not have as a Source", async () => {
      const { t, reads, again } = visibleAgain(() => json([{ name: "m", content: false }, { name: "elsewhere", content: true }]));
      await again();
      expect(reads).toHaveLength(1);
      expect(changes(t)).toEqual([]);
    });

    it("tells the model a revocation, and nothing when the flag is unchanged", async () => {
      const { t, again } = visibleAgain(() => json([{ name: "m", content: false }]), true);
      await again();
      await again();
      expect(changes(t)).toEqual([{ ContentPermissionChanged: false }]);
    });

    it("keeps the value when the list cannot be read, or is not a list", async () => {
      const granting = [{ name: "m", content: true }];
      for (const failing of [() => json(granting, 500), () => json(granting, 401), () => Promise.reject(new TypeError("network"))]) {
        const { t, reads, again } = visibleAgain(failing);
        await again();
        expect(reads).toHaveLength(1);
        expect(changes(t)).toEqual([]);
      }
    });

    it("changes nothing when the window was closed before the answer arrived", async () => {
      let release = () => {};
      const { t, reads, again } = visibleAgain(() => new Promise<Response>((r) => (release = () => r(json([{ name: "m", content: true }])))));
      await again();
      expect(reads).toHaveLength(1); // the read is pending
      t.host.close();
      release();
      await flush();
      expect(changes(t)).toEqual([]);
    });

    it("shares one read between overlapping checks, then reads once more, and the last answer wins", async () => {
      const waiting: ((r: Response) => void)[] = [];
      const { t, reads, check } = visibleAgain(() => new Promise<Response>((r) => waiting.push(r)));
      check();
      await flush();
      await flush();
      check();
      check();
      await flush();
      await flush();
      expect(reads).toHaveLength(1);
      waiting[0]!(json([{ name: "m", content: true }])); // the stale answer
      await flush();
      await flush();
      expect(reads).toHaveLength(2); // exactly one follow-up for the two checks
      waiting[1]!(json([{ name: "m", content: false }]));
      await flush();
      await flush();
      expect(reads).toHaveLength(2);
      expect(changes(t).at(-1)).toEqual({ ContentPermissionChanged: false });
    });

    it("is driven by a reopened event stream too, and a changed principal reads no list", async () => {
      const streams: Map<string, (e: { data: string }) => void>[] = [];
      const eventSource = () => {
        const listeners = new Map<string, (e: { data: string }) => void>();
        streams.push(listeners);
        return { readyState: 1, addEventListener: (n: string, l: (e: { data: string }) => void) => void listeners.set(n, l), close: () => {} };
      };
      const same = visibleAgain(() => json([{ name: "m", content: true }]), false, { eventSource });
      streams[0]!.get("open")!({ data: "" });
      streams[0]!.get("open")!({ data: "" }); // the second open is a reopen
      await flush();
      await flush();
      expect(same.reads).toHaveLength(1);
      expect(changes(same.t)).toEqual([{ ContentPermissionChanged: true }]);

      const other = server(() => json([{ name: "m", content: true }]), () => json({ username: "someone-else" }));
      const t = setup(undefined, { fetch: other.fetcher, contentPermission: false, databases: ["m"], eventSource, onSessionChanged: vi.fn() });
      t.host.start({ admin: false, username: "a" });
      const own = streams.at(-1)!;
      own.get("open")!({ data: "" });
      own.get("open")!({ data: "" });
      await flush();
      await flush();
      expect(other.reads).toHaveLength(0);
      expect(t.deps.onSessionChanged).toHaveBeenCalled();
    });
  });

  describe("signing out at the OIDC provider", () => {
    const signOutScript = (e: any) => (e === "Opened" ? [{ UserMenuAction: { item: "SignOut", server: null } }] : []);
    const LOGOUT = "https://idp.example/end-session/?id_token_hint=x&client_id=c&post_logout_redirect_uri=https%3A%2F%2Fh.example%2F%3Fsigned-out";
    const answering = (status: number, body?: unknown) =>
      (async () => (status === 204 ? new Response(null, { status }) : new Response(JSON.stringify(body), { status }))) as unknown as typeof fetch;

    it("goes to the provider's logout address after the local data is wiped, not to the sign-in page", async () => {
      const order: string[] = [];
      const wipe = vi.fn(async () => void order.push("wiped"));
      const navigate = vi.fn((url: string) => void order.push(url));
      const t = setup(signOutScript, {
        fetch: answering(200, { logout_url: LOGOUT }),
        navigate,
        local: () => ({ handle: () => false, restoreKept: async () => {}, wipe, close: () => {} }),
      });
      t.host.send("Opened");
      await flush();
      expect(order).toEqual(["wiped", LOGOUT]);
      expect(t.deps.onSignedOut).not.toHaveBeenCalled();
    });

    it("signs out as before when the answer has no logout address", async () => {
      const navigate = vi.fn();
      const t = setup(signOutScript, { fetch: answering(204), navigate });
      t.host.send("Opened");
      await flush();
      expect(navigate).not.toHaveBeenCalled();
      expect(t.deps.onSignedOut).toHaveBeenCalledTimes(1);
    });

    it("never navigates to an address that is not http(s)", async () => {
      const navigate = vi.fn();
      const t = setup(signOutScript, { fetch: answering(200, { logout_url: "javascript:alert(1)" }), navigate });
      t.host.send("Opened");
      await flush();
      expect(navigate).not.toHaveBeenCalled();
      expect(t.deps.onSignedOut).toHaveBeenCalledTimes(1);
    });

    it("holds the way to the provider while the local data could not be deleted, and goes on when asked", async () => {
      const navigate = vi.fn();
      let proceed: (() => void) | undefined;
      const t = setup(signOutScript, {
        fetch: answering(200, { logout_url: LOGOUT }),
        navigate,
        onContinueSignOut: (go) => (proceed = go),
        local: () => ({ handle: () => false, restoreKept: async () => {}, wipe: () => Promise.reject(new Error("wipe-timeout")), close: () => {} }),
      });
      t.host.send("Opened");
      await flush();
      expect(t.deps.onNotice).toHaveBeenCalledWith({ id: "local-data-not-deleted-access", args: {} });
      expect(navigate).not.toHaveBeenCalled();
      proceed!();
      expect(navigate).toHaveBeenCalledWith(LOGOUT);
    });
  });

  describe("behind Cloudflare Access", () => {
    const signOutScript = (e: any) => (e === "Opened" ? [{ UserMenuAction: { item: "SignOut", server: null } }] : []);

    it("signs out of a Cloudflare Access sign-in by wiping this browser's data and going to the host's logout, ignoring the base path", async () => {
      const order: string[] = [];
      const wipe = vi.fn(async () => void order.push("wiped"));
      const navigate = vi.fn((url: string) => void order.push(url));
      const t = setup(signOutScript, {
        signIn: "cloudflare_access",
        navigate,
        local: () => ({ handle: () => false, restoreKept: async () => {}, wipe, close: () => {} }),
      });
      t.host.send("Opened");
      await flush();
      expect(order).toEqual(["wiped", "https://h.example/cdn-cgi/access/logout"]);
      // no session to end, and no sign-in page flashes before the navigation
      expect(t.fetchCalls).toEqual([]);
      expect(t.deps.onSignedOut).not.toHaveBeenCalled();
    });

    it("does not leave silently when the local data cannot be deleted: it says so and goes on when asked", async () => {
      const navigate = vi.fn();
      let proceed: (() => void) | undefined;
      const t = setup(signOutScript, {
        signIn: "cloudflare_access",
        navigate,
        onContinueSignOut: (go) => (proceed = go),
        local: () => ({ handle: () => false, restoreKept: async () => {}, wipe: () => Promise.reject(new Error("wipe-timeout")), close: () => {} }),
      });
      t.host.send("Opened");
      await flush();
      expect(t.deps.onNotice).toHaveBeenCalledWith({ id: "local-data-not-deleted-access", args: {} });
      expect(navigate).not.toHaveBeenCalled();
      proceed!();
      expect(navigate).toHaveBeenCalledWith("https://h.example/cdn-cgi/access/logout");
    });

    const asking = (answer: () => Response | Promise<Response>) =>
      (async (url: string, init?: RequestInit) => {
        if (init?.method === "DELETE") return new Response(null, { status: 204 });
        if (String(url).endsWith("api/v1/user")) return answer();
        return new Response("[]", { status: 200 });
      }) as unknown as typeof fetch;

    it("reloads the identity after a session ends, when Cloudflare Access names a User", async () => {
      const t = setup(signOutScript, {
        signIn: "session",
        onSessionChanged: vi.fn(),
        fetch: asking(() => new Response(JSON.stringify({ username: "carol", is_admin: false, guest: false, sign_in: "cloudflare_access" }), { status: 200 })),
      });
      t.host.send("Opened");
      await flush();
      expect(t.deps.onSessionChanged).toHaveBeenCalledTimes(1);
      expect(t.deps.onSignedOut).not.toHaveBeenCalled();
    });

    it("keeps the 'local data not deleted' notice through the reboot after a session ends", async () => {
      const order: string[] = [];
      const t = setup(signOutScript, {
        signIn: "session",
        onNotice: vi.fn(() => void order.push("notice")),
        onSessionChanged: vi.fn(() => void order.push("reboot")),
        local: () => ({ handle: () => false, restoreKept: async () => {}, wipe: () => Promise.reject(new Error("x")), close: () => {} }),
        fetch: asking(() => new Response(JSON.stringify({ username: "carol", sign_in: "cloudflare_access" }), { status: 200 })),
      });
      t.host.send("Opened");
      await flush();
      expect(order).toEqual(["notice", "reboot"]);
      expect(t.deps.onNotice).toHaveBeenCalledWith({ id: "local-data-not-deleted", args: {} });
    });

    it("signs out as before when nobody is named after a session ends", async () => {
      for (const answer of [() => new Response("{}", { status: 401 }), () => new Response(JSON.stringify({ guest: true }), { status: 200 }), () => Promise.reject(new TypeError("network"))]) {
        const t = setup(signOutScript, { signIn: "session", onSessionChanged: vi.fn(), fetch: asking(answer) });
        t.host.send("Opened");
        await flush();
        expect(t.deps.onSignedOut).toHaveBeenCalledTimes(1);
        expect(t.deps.onSessionChanged).not.toHaveBeenCalled();
      }
    });

    it("tells the page when Cloudflare Access ended, instead of showing the Server as down", async () => {
      const streams = fakeStreams();
      const expired = vi.fn(async () => true);
      const t = setup(undefined, {
        signIn: "cloudflare_access",
        accessExpired: expired,
        onAccessExpired: vi.fn(),
        eventSource: streams.eventSource,
      });
      t.host.start({ admin: false, username: "carol" });
      streams.fail();
      await flush();
      expect(t.deps.onAccessExpired).toHaveBeenCalledTimes(1);
      expect(t.deps.onNotice).not.toHaveBeenCalledWith({ id: "ui-events-failed", args: {} });
      expect(t.timers).toEqual([]); // no retry loop
    });

    it("asks about the expiry for any sign-in, a session included", async () => {
      const streams = fakeStreams();
      const t = setup(undefined, { signIn: "session", accessExpired: async () => true, onAccessExpired: vi.fn(), eventSource: streams.eventSource });
      t.host.start({ admin: false, username: "admin" });
      streams.fail();
      await flush();
      expect(t.deps.onAccessExpired).toHaveBeenCalledTimes(1);
    });

    it("still says the stream failed when Cloudflare Access did not end", async () => {
      const streams = fakeStreams();
      const t = setup(undefined, {
        signIn: "cloudflare_access",
        accessExpired: async () => false,
        onAccessExpired: vi.fn(),
        eventSource: streams.eventSource,
      });
      t.host.start({ admin: false, username: "carol" });
      streams.fail();
      await flush();
      expect(t.deps.onAccessExpired).not.toHaveBeenCalled();
      expect(t.deps.onNotice).toHaveBeenCalledWith({ id: "ui-events-failed", args: {} });
    });
  });

  it("signs out cleanly even when the sign-out request fails", async () => {
    const unhandled = vi.fn();
    process.on("unhandledRejection", unhandled);
    const t = setup((e) => (e === "Opened" ? [{ UserMenuAction: { item: "SignOut", server: null } }] : []), {
      fetch: (async () => {
        throw new TypeError("network");
      }) as unknown as typeof fetch,
    });
    t.host.send("Opened");
    await flush();
    await flush();
    process.off("unhandledRejection", unhandled);
    expect(unhandled).not.toHaveBeenCalled();
    expect(t.deps.onSignedOut).toHaveBeenCalledTimes(1);
  });

  it("validates account Saved searches like stored ones and counts the bad", async () => {
    const t = setup(undefined, {
      fetch: (async () =>
        new Response(JSON.stringify([{ id: 1, name: "A", query: "q", view_settings: {} }, { id: 2 }, { id: 3, name: "B", query: 7 }, { name: "NoId", query: "q" }]), { status: 200 })) as unknown as typeof fetch,
    });
    t.host.start({ admin: false });
    await flush();
    const account = t.model.events.filter((e) => e.SavedSearchesLoaded?.store?.Account).at(-1).SavedSearchesLoaded;
    expect(account.searches.map((s: any) => s.name)).toEqual(["A"]);
    expect(account.skipped).toBe(3);
  });

  it("treats a 401 as signed out in Saved search calls and the preview", async () => {
    const store = { Account: { server: "s" } };
    const search = { name: "A", store, query: "q", view_settings: {}, id: null };
    const t = setup((e) => (e === "Opened" ? [{ SaveSearch: { search } }] : []), {
      fetch: (async () => new Response("{}", { status: 401 })) as unknown as typeof fetch,
    });
    t.host.send("Opened");
    await flush();
    expect(t.deps.onSignedOut).toHaveBeenCalledTimes(1);
  });

  it("loads a preview through the host", async () => {
    const t = setup(undefined, {
      fetch: (async (url: string) => {
        expect(url).toBe(`${BASE}api/v1/databases/media/preview?path=%2Fa.txt`);
        return new Response(JSON.stringify({ kind: "text", text: "hi" }), { status: 200 });
      }) as unknown as typeof fetch,
    });
    const row = { source: "media", hit: { path: "/a.txt" } } as any;
    expect(await t.host.loadPreview(row, new AbortController().signal)).toEqual({ kind: "text", text: "hi" });
  });
});

describe("Host preview refusals", () => {
  it("carries Retry-After of a 429 so the pane can say when to try again", async () => {
    const t = setup(undefined, {
      fetch: (async () => new Response(JSON.stringify({ code: "rate_limited" }), { status: 429, headers: { "retry-after": "6.2" } })) as unknown as typeof fetch,
    });
    const row = { source: "media", hit: { path: "/a.txt" } } as any;
    expect(await t.host.loadPreview(row, new AbortController().signal)).toEqual({ kind: "none", reason: "rate_limited", retry_after: 7 });
  });
});

describe("Host key routing", () => {
  const key = (k: string, extra: Partial<{ ctrlKey: boolean; shiftKey: boolean; altKey: boolean; metaKey: boolean }> = {}) => ({
    key: k,
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    metaKey: false,
    ...extra,
  });

  it("forwards every key to the model and stops the browser only for keys the model claims", () => {
    const claimed = setup(undefined);
    const model = fakeModel(() => [], true);
    const t = new Host(model, claimed.deps);
    expect(t.pressKey(key("l", { ctrlKey: true }))).toBe(true);
    expect(model.events[0]).toEqual({ KeyPressed: { key: { Char: "l" }, modifiers: { ctrl: true, shift: false, alt: false, meta: false } } });

    const unclaimed = setup();
    expect(unclaimed.host.pressKey(key("v", { ctrlKey: true }))).toBe(false);
    expect(unclaimed.model.events).toHaveLength(1);
  });

  it("ignores keys the model has no name for", () => {
    const t = setup();
    expect(t.host.pressKey(key("Shift"))).toBe(false);
    expect(t.model.events).toEqual([]);
  });

  it("sends every key as KeyPressed, Tab and the History arrows included: the model decides what they do", () => {
    const model = fakeModel();
    const t = new Host(model, setup().deps);
    for (const k of ["Tab", "ArrowDown", "ArrowUp", "Enter"]) t.pressKey(key(k));
    expect(model.events.map((e) => e.KeyPressed.key)).toEqual(["Tab", "Down", "Up", "Enter"]);
  });

  it("names the page and end keys for the model", () => {
    const model = fakeModel();
    const t = new Host(model, setup().deps);
    for (const k of ["PageUp", "PageDown", "Home", "End"]) t.pressKey(key(k));
    expect(model.events.map((e) => e.KeyPressed.key)).toEqual(["PageUp", "PageDown", "Home", "End"]);
  });

  it("keeps the case of a typed character, which the model types into the Query", () => {
    const model = fakeModel();
    const t = new Host(model, setup().deps);
    t.pressKey(key("Y", { shiftKey: true }));
    expect(model.events[0].KeyPressed.key).toEqual({ Char: "Y" });
  });

  it("tells the model when the page's focus was outside the Query field, and still stops the browser only for claimed keys", () => {
    const model = fakeModel(() => [], true);
    const t = new Host(model, setup().deps);
    expect(t.pressKey(key("x"), false)).toBe(true);
    expect(model.events).toEqual([{ KeyPressedOutsideQueryField: { key: { Char: "x" }, modifiers: { ctrl: false, shift: false, alt: false, meta: false } } }]);
    const unclaimed = setup();
    expect(unclaimed.host.pressKey(key("x"), false)).toBe(false);
  });

  it("shows the model's History highlight in the view", () => {
    const model = fakeModel();
    model.view = () => JSON.stringify({ query: "", suggestions: [], history: ["a", "b"], history_highlight: 1, focus: "Query" });
    expect(new Host(model, setup().deps).view().history_highlight).toBe(1);
  });
});

describe("modelEventFor", () => {
  it("maps the Admin's detail and the Update ends to Settings events, and nothing else", () => {
    const S = "https://h.example/locate64";
    const detail = settingsEventFor("update_detail", { database: "m", phase: "scanning", files: 3, folders: 1, bytes: 9, errors: 0, recent_dir: "/x", started: 2, previous_entries: 10 }, S, 5) as any;
    expect(detail.ServerUpdateDetailReceived).toMatchObject({ server: S, database: "m", report: { previous_entries: 10, now: 5, progress: { files: 3, started: 2 } } });
    expect(settingsEventFor("update_cancelled", { database: "m" }, S, 7)).toEqual({
      ServerUpdateFinished: { server: S, database: "m", outcome: "Cancelled", now: { secs_since_epoch: 7, nanos_since_epoch: 0 } },
    });
    expect(settingsEventFor("update_progress", { database: "m", phase: "writing" }, S, 7)).toBeNull();
    expect(settingsEventFor("index_updated", { database: "m" }, S, 7)).toBeNull();
  });

  it("maps config_changed to the Settings model, for each part", () => {
    const S = "https://h.example/locate64";
    const parts = { databases: "Databases", users: "Users", access: "Access", web_links: "WebLinks", settings: "Settings", saved_searches: "SavedSearches" };
    for (const [wire, part] of Object.entries(parts)) {
      expect(settingsEventFor("config_changed", { part: wire }, S, 7)).toEqual({ ServerConfigChanged: { server: S, part, database: null } });
    }
    expect(settingsEventFor("config_changed", { part: "databases", database: "m" }, S, 7)).toEqual({
      ServerConfigChanged: { server: S, part: "Databases", database: "m" },
    });
    expect(settingsEventFor("config_changed", { part: "nonsense" }, S, 7)).toBeNull();
    expect(modelEventFor("config_changed", { part: "databases" }, 5)).toBeNull();
  });

  it("maps update progress and outcomes, and ignores resync", () => {
    expect(modelEventFor("update_failed", { database: "m" }, 5)).toEqual({ UpdateFinished: { source: "m", outcome: "Failed", now: 5 } });
    expect(modelEventFor("update_progress", { database: "m", phase: "building" }, 5)).toEqual({ UpdatePhaseReported: { source: "m", phase: "building" } });
    const detail = modelEventFor("update_detail", { database: "m", phase: "scanning", files: 3, folders: 1, bytes: 9, errors: 0, recent_dir: "/x", started: 2, previous_entries: null }, 5) as any;
    expect(detail.UpdateProgressReported.report).toEqual({
      progress: { phase: "scanning", files: 3, folders: 1, bytes: 9, errors: 0, recent_dir: "/x", started: 2 },
      previous_entries: null,
      now: 5,
    });
    expect(modelEventFor("resync", {}, 5)).toBeNull();
  });
});

describe("links", () => {
  it("encodes like the core's link builder", () => {
    expect(percentEncode("a b/ü!'()*~-._")).toBe("a%20b%2F%C3%BC%21%27%28%29%2A~-._");
    expect(hitLink("https://s", "db", "/p")).toBe("https://s/open?db=db&path=%2Fp");
    expect(hitLink("https://s/", "db", "/p")).toBe("https://s/open?db=db&path=%2Fp");
  });
});

