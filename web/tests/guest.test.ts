import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";

const platforms = vi.hoisted(() => [] as any[]);
const wasmFile = join(process.cwd(), "src/lib/wasm/locate64_wasm_bg.wasm");

vi.mock("../src/lib/wasm", async () => {
  const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
  wasm.initSync({ module: readFileSync(wasmFile) });
  return {
    createModel: async (sources: unknown, platform: unknown) => (platforms.push(platform), new wasm.SearchWindowModel(JSON.stringify(sources), JSON.stringify(platform))),
    createSettingsModel: async (platform: unknown) => new wasm.SettingsWindowModel(JSON.stringify(platform)),
    loadTransformPresets: async () => JSON.parse(wasm.transformPresets()),
  };
});

class FakeEventSource {
  static all: FakeEventSource[] = [];
  closed = false;
  readyState = 1;
  listeners = new Map<string, (e: { data: string }) => void>();
  constructor(public url: string) {
    FakeEventSource.all.push(this);
  }
  addEventListener(name: string, l: (e: { data: string }) => void) {
    this.listeners.set(name, l);
  }
  close() {
    this.closed = true;
  }
}

afterEach(() => {
  cleanup();
  history.replaceState({}, "", "/");
  localStorage.clear();
  vi.restoreAllMocks();
  FakeEventSource.all = [];
  vi.unstubAllGlobals();
});

const reply = (body: unknown, status = 200, headers: Record<string, string> = {}) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json", ...headers } });

const HIT = { database: "media", path: "/pics/Beach.jpg", name: "Beach.jpg", type: "file", flags: {}, size: 2048, mtime: 1_700_000_000, name_match_ranges: [[0, 5]], rank_class: "prefix" };

interface Call {
  method: string;
  path: string;
}

/** A Server with guest access: `signedIn` says who the cookie names; `route` answers first. */
function serverOf(options: { info?: Record<string, unknown>; route?: (c: Call, init?: RequestInit) => Response | undefined } = {}) {
  const calls: Call[] = [];
  const state = { signedIn: false, signedOut: false, user: "alice" };
  const info = { name: "Mirror", version: "1", guest_access: true, guest_has_access: true, sign_in_methods: ["password"], ...options.info };
  vi.stubGlobal("EventSource", FakeEventSource);
  vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
    const call: Call = { method: init?.method ?? "GET", path: new URL(url).pathname };
    calls.push(call);
    const own = options.route?.(call, init);
    if (own) return own;
    if (call.path.endsWith("api/v1/server-info")) return reply(info);
    if (call.path.endsWith("api/v1/session") && call.method === "POST") {
      state.signedIn = true;
      return reply({}, 200);
    }
    if (call.path.endsWith("api/v1/session") && call.method === "DELETE") {
      state.signedIn = false;
      return new Response(null, { status: 204 });
    }
    if (call.path.endsWith("api/v1/user")) {
      if (state.signedIn) return reply({ username: state.user, is_admin: false, guest: false });
      return info.guest_access ? reply({ guest: true }) : reply({ code: "unauthorized" }, 401);
    }
    if (call.path.endsWith("api/v1/databases")) return reply([{ name: "media" }]);
    if (call.path.endsWith("api/v1/saved-searches") && !state.signedIn) return reply({ code: "unauthorized" }, 401);
    if (call.path.endsWith("api/v1/search")) return reply({ result_id: null, offset: 0, hits: [HIT], total: 1, capped: false });
    return reply([]);
  });
  return { calls, state, info };
}

describe.skipIf(!existsSync(wasmFile))("Guest on the web", () => {
  it("opens the search window as the Guest when the Server says the Guest can see something, with the Server's name", async () => {
    const { calls } = serverOf();
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByText("Mirror")).toBeTruthy();
    expect(screen.getByText("Guest")).toBeTruthy();
    expect(screen.queryByLabelText("Password")).toBeNull();
    // no account Saved searches for the Guest: the endpoint would answer 401 and end the window
    expect(calls.some((c) => c.path.endsWith("api/v1/saved-searches"))).toBe(false);
  });

  it("passes the model the content Permission the Databases list reports, for the Guest too", async () => {
    platforms.length = 0;
    serverOf({ route: (c) => (c.path.endsWith("api/v1/databases") ? reply([{ name: "media", content: false }]) : undefined) });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await screen.findByText("Guest");
    expect(platforms.at(-1).content_permission).toBe(false);
    cleanup();
    serverOf({ route: (c) => (c.path.endsWith("api/v1/databases") ? reply([{ name: "media", content: true }]) : undefined) });
    render(App);
    await screen.findByText("Guest");
    expect(platforms.at(-1).content_permission).toBe(true);
  });

  it("lands on the sign-in page when the Guest can see nothing, or guest access is off", async () => {
    serverOf({ info: { guest_has_access: false } });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByLabelText("Password")).toBeTruthy();
    cleanup();
    serverOf({ info: { guest_access: false, guest_has_access: false } });
    render(App);
    expect(await screen.findByLabelText("Password")).toBeTruthy();
  });

  it("offers the Guest only Sign in and the language, and shows no Update, token or account features", async () => {
    serverOf();
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    expect(screen.getAllByRole("menuitem").map((i) => i.textContent)).toEqual(["Sign in"]);
    expect(screen.getByLabelText("Language")).toBeTruthy();
  });

  it("lands on the sign-in page, not on 'load failed', when the Databases answer 401 during boot", async () => {
    serverOf({ route: (c) => (c.path.endsWith("api/v1/databases") ? reply({ code: "unauthorized" }, 401) : undefined) });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByLabelText("Password")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows the Guest a visible Sign in button in the menu bar that opens the sign-in page", async () => {
    serverOf();
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await screen.findByText("Guest");
    await fireEvent.click(within(screen.getByRole("navigation", { name: "Menu" })).getByRole("button", { name: "Sign in" }));
    expect(await screen.findByLabelText("Password")).toBeTruthy();
  });

  it("puts a note with Sign in above the Guest's results, and it opens the sign-in page too", async () => {
    serverOf();
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await screen.findByText("Guest");
    const note = document.querySelector<HTMLElement>(".main .guest-note")!;
    expect(note.textContent).toContain("browsing as the Guest");
    await fireEvent.click(within(note).getByRole("button", { name: "Sign in" }));
    expect(await screen.findByLabelText("Password")).toBeTruthy();
  });

  const signInFromGuest = async () => {
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Sign in" }));
    await fireEvent.input(await screen.findByLabelText("Username"), { target: { value: "alice" } });
    await fireEvent.input(screen.getByLabelText("Password"), { target: { value: "pw" } });
    await fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
  };

  it("gives the User's window the User's content Permission after signing in from the Guest's, which had none", async () => {
    platforms.length = 0;
    let signedIn = () => false;
    const server = serverOf({
      route: (c) => (c.path.endsWith("api/v1/databases") ? reply([{ name: "media", content: signedIn() }]) : undefined),
    });
    signedIn = () => server.state.signedIn;
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await screen.findByText("Guest");
    expect(platforms.at(-1).content_permission).toBe(false);
    await signInFromGuest();
    await waitFor(() => expect(platforms.at(-1).content_permission).toBe(true));
    expect(platforms).toHaveLength(2);
  });

  it("switches from the Guest header to the User's own view with one boot, not a reload loop", async () => {
    const { calls } = serverOf();
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await signInFromGuest();
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await waitFor(() => expect(screen.getAllByRole("menuitem").map((i) => i.textContent)).toEqual(["Account\u2026", "Saved searches", "Sign out"]));
    expect(screen.queryByText("Guest")).toBeNull();
    await new Promise((r) => setTimeout(r, 50));
    // boot, then the boot after signing in: nothing more
    expect(calls.filter((c) => c.path.endsWith("api/v1/user"))).toHaveLength(2);
    // the Guest's window is gone: one stream open
    expect(FakeEventSource.all.filter((e) => !e.closed)).toHaveLength(1);
  });

  it("shows each principal only its own History and local Saved searches, also right after signing in and out", async () => {
    const saved = (name: string) => JSON.stringify([{ name, query: `q-${name}`, store: "Local" }]);
    localStorage.setItem("locate64:/:history", JSON.stringify(["user-history"]));
    localStorage.setItem("locate64:/:saved-searches", saved("user-saved"));
    localStorage.setItem("locate64:/:guest:history", JSON.stringify(["guest-history"]));
    localStorage.setItem("locate64:/:guest:saved-searches", saved("guest-saved"));
    serverOf();
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByText("guest-history")).toBeTruthy();
    expect(screen.getAllByText("guest-saved").length).toBeGreaterThan(0);
    expect(screen.queryByText("user-history")).toBeNull();
    expect(screen.queryByText("user-saved")).toBeNull();

    await signInFromGuest();
    expect(await screen.findByText("user-history")).toBeTruthy();
    expect(screen.getAllByText("user-saved").length).toBeGreaterThan(0);
    expect(screen.queryByText("guest-history")).toBeNull();
    expect(screen.queryByText("guest-saved")).toBeNull();

    await fireEvent.click(screen.getByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Sign out" }));
    expect(await screen.findByLabelText("Password")).toBeTruthy();
    expect(screen.queryByText("user-history")).toBeNull();
    expect(screen.queryByText("guest-history")).toBeNull();
  });

  it("opens the Settings dialog for the Guest with only the sections kept in the browser", async () => {
    history.replaceState({}, "", "/settings");
    const { calls } = serverOf();
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByRole("heading", { name: "Settings" })).toBeTruthy();
    // Sign in is the first category, and the Guest has no account ones
    const nav = within(screen.getByRole("navigation", { name: "Settings categories" }));
    expect(nav.queryByRole("button", { name: "Account" })).toBeNull();
    expect(nav.getByRole("button", { name: "Sign in" }).getAttribute("aria-current")).toBe("true");
    await fireEvent.click(nav.getByRole("button", { name: "General" }));
    expect(screen.getByRole("heading", { name: "History" })).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "API tokens" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Administration" })).toBeNull();
    expect(calls.some((c) => c.path.endsWith("api/v1/tokens"))).toBe(false);
  });

  describe("a resync across principals", () => {
    const type = async (value: string) => {
      await screen.findByRole("button", { name: /Account/ });
      await fireEvent.input(document.querySelector<HTMLInputElement>("[data-query-field]")!, { target: { value } });
    };
    const resync = () => FakeEventSource.all.filter((e) => !e.closed).at(-1)!.listeners.get("resync")!({ data: "{}" });
    const searches = (calls: Call[]) => calls.filter((c) => c.path.endsWith("api/v1/search")).length;

    it("does not run the User's Query as the Guest when the cookie is gone", async () => {
      const { calls, state } = serverOf();
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await signInFromGuest();
      await type("secret-user-query");
      await new Promise((r) => setTimeout(r, 700));
      const before = searches(calls);
      state.signedIn = false;
      resync();
      expect(await screen.findByText("Guest")).toBeTruthy();
      await new Promise((r) => setTimeout(r, 700));
      expect(searches(calls)).toBe(before);
      expect(JSON.parse(localStorage.getItem("locate64:/:guest:history") ?? "[]")).not.toContain("secret-user-query");
    });

    const failedResync = async (afterFailure: (state: { signedIn: boolean }) => void) => {
      let down = false;
      const { calls, state } = serverOf({ route: (c) => (down && c.path.endsWith("api/v1/user") ? reply({}, 503) : undefined) });
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await signInFromGuest();
      await type("kept-query");
      await new Promise((r) => setTimeout(r, 700));
      const before = searches(calls);
      down = true;
      resync();
      await fireEvent.click(await screen.findByRole("button", { name: "Try again" }));
      // still down: the Query stays for the next Retry
      await screen.findByRole("button", { name: "Try again" });
      down = false;
      afterFailure(state);
      await fireEvent.click(screen.getByRole("button", { name: "Try again" }));
      await screen.findByRole("button", { name: /Account/ });
      await new Promise((r) => setTimeout(r, 700));
      return searches(calls) - before;
    };

    it("keeps the Query for a Retry after a resync met a failing Server", async () => {
      expect(await failedResync(() => {})).toBe(1);
    });

    it("does not run the kept Query for another principal after the Retry", async () => {
      expect(await failedResync((state) => (state.signedIn = false))).toBe(0);
    });

    it("does not run the Guest's Query for the User who signs in after the resync ended on the sign-in page", async () => {
      const { calls, info } = serverOf();
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await type("guest-query");
      await new Promise((r) => setTimeout(r, 700));
      info.guest_has_access = false;
      resync();
      await fireEvent.input(await screen.findByLabelText("Username"), { target: { value: "alice" } });
      const before = searches(calls);
      await fireEvent.input(screen.getByLabelText("Password"), { target: { value: "pw" } });
      await fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
      await screen.findByRole("button", { name: /Account/ });
      await new Promise((r) => setTimeout(r, 700));
      expect(searches(calls)).toBe(before);
    });
  });

  it("ends in the sign-in page, not the Guest window, when a session check runs during an explicit sign-out", async () => {
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    const { state } = serverOf({
      route: (c) => {
        if (c.method === "DELETE" && c.path.endsWith("api/v1/session")) {
          state.signedIn = false;
          return gate.then(() => new Response(null, { status: 204 })) as any;
        }
        return undefined;
      },
    });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await signInFromGuest();
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Sign out" }));
    await new Promise((r) => setTimeout(r, 20));
    document.dispatchEvent(new Event("visibilitychange"));
    await new Promise((r) => setTimeout(r, 50));
    release();
    expect(await screen.findByLabelText("Password")).toBeTruthy();
    await new Promise((r) => setTimeout(r, 100));
    expect(screen.queryByText("Guest")).toBeNull();
  });

  it("ends in the sign-in page when a session check already under way is answered as the Guest during the sign-out", async () => {
    let releaseDelete!: () => void;
    let releaseUser!: () => void;
    const deleteGate = new Promise<void>((r) => (releaseDelete = r));
    const userGate = new Promise<void>((r) => (releaseUser = r));
    let holdUser = false;
    const { state } = serverOf({
      route: (c) => {
        if (c.method === "DELETE" && c.path.endsWith("api/v1/session")) {
          state.signedIn = false;
          return deleteGate.then(() => new Response(null, { status: 204 })) as any;
        }
        if (holdUser && c.path.endsWith("api/v1/user")) {
          holdUser = false;
          return userGate.then(() => new Response(JSON.stringify({ guest: true }), { status: 200 })) as any;
        }
        return undefined;
      },
    });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await signInFromGuest();
    const account = await screen.findByRole("button", { name: /Account/ }); // the User's window is open
    holdUser = true;
    document.dispatchEvent(new Event("visibilitychange"));
    expect(holdUser).toBe(false); // the check is under way
    await fireEvent.click(account);
    await fireEvent.click(screen.getByRole("menuitem", { name: "Sign out" }));
    releaseUser();
    await new Promise((r) => setTimeout(r, 50));
    releaseDelete();
    expect(await screen.findByLabelText("Password")).toBeTruthy();
    await new Promise((r) => setTimeout(r, 100));
    expect(screen.queryByText("Guest")).toBeNull();
  });

  describe("a session that changed in another tab", () => {
    const back = () => document.dispatchEvent(new Event("visibilitychange"));
    const settle = () => new Promise((r) => setTimeout(r, 100));
    const userCalls = (calls: Call[]) => calls.filter((c) => c.path.endsWith("api/v1/user")).length;
    const accountSearches = (calls: Call[]) => calls.filter((c) => c.path.endsWith("api/v1/saved-searches")).length;

    it("shows the Guest instead of the User when the cookie is gone, and not the User's History", async () => {
      localStorage.setItem("locate64:/:history", JSON.stringify(["user-history"]));
      const { state } = serverOf();
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await signInFromGuest();
      expect(await screen.findByText("user-history")).toBeTruthy();
      state.signedIn = false;
      back();
      expect(await screen.findByText("Guest")).toBeTruthy();
      expect(screen.queryByText("user-history")).toBeNull();
      expect(FakeEventSource.all.filter((e) => !e.closed)).toHaveLength(1);
    });

    it("shows the User instead of the Guest when another tab signed in", async () => {
      localStorage.setItem("locate64:/:guest:history", JSON.stringify(["guest-history"]));
      const { state } = serverOf();
      const { default: App } = await import("../src/App.svelte");
      render(App);
      expect(await screen.findByText("guest-history")).toBeTruthy();
      state.signedIn = true;
      back();
      await waitFor(() => expect(screen.queryByText("Guest")).toBeNull());
      expect(screen.queryByText("guest-history")).toBeNull();
    });

    it("loads the other User's account Saved searches when another tab signed in as someone else", async () => {
      const { calls, state } = serverOf();
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await signInFromGuest();
      await waitFor(() => expect(accountSearches(calls)).toBe(1));
      state.user = "bob";
      back();
      await waitFor(() => expect(accountSearches(calls)).toBe(2));
    });

    it("keeps the window when the session is unchanged", async () => {
      const { calls } = serverOf();
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await signInFromGuest();
      await screen.findByRole("button", { name: /Account/ });
      const before = userCalls(calls);
      back();
      await waitFor(() => expect(userCalls(calls)).toBe(before + 1));
      await settle();
      expect(userCalls(calls)).toBe(before + 1);
      expect(FakeEventSource.all.filter((e) => !e.closed)).toHaveLength(1);
      expect(FakeEventSource.all).toHaveLength(2);
    });

    it("keeps the window when the check cannot reach the Server", async () => {
      let down = false;
      serverOf({ route: (c) => { if (down && c.path.endsWith("api/v1/user")) throw new Error("offline"); return undefined; } });
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await signInFromGuest();
      await screen.findByRole("button", { name: /Account/ });
      down = true;
      back();
      await settle();
      expect(screen.queryByLabelText("Password")).toBeNull();
      expect(FakeEventSource.all.filter((e) => !e.closed)).toHaveLength(1);
    });

    it("checks again when the event stream opens a second time", async () => {
      const { state } = serverOf();
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await signInFromGuest();
      await screen.findByRole("button", { name: /Account/ });
      const stream = FakeEventSource.all.filter((e) => !e.closed).at(-1)!;
      stream.listeners.get("open")!({ data: "" });
      state.signedIn = false;
      stream.listeners.get("open")!({ data: "" });
      expect(await screen.findByText("Guest")).toBeTruthy();
    });

    it("checks the session before the stream is opened again, and a Guest answer is a change", async () => {
      const { state } = serverOf();
      const { default: App } = await import("../src/App.svelte");
      vi.useFakeTimers({ toFake: ["setTimeout"], shouldAdvanceTime: true });
      try {
        render(App);
        await signInFromGuest();
        await screen.findByRole("button", { name: /Account/ });
        const stream = FakeEventSource.all.filter((e) => !e.closed).at(-1)!;
        state.signedIn = false;
        (stream as any).readyState = 2;
        stream.listeners.get("error")!({ data: "" });
        await vi.advanceTimersByTimeAsync(2_500);
        expect(await screen.findByText("Guest")).toBeTruthy();
      } finally {
        vi.useRealTimers();
      }
    });
  });

  describe("limits", () => {
    const search = async () => {
      await screen.findByRole("button", { name: /Account/ });
      const input = document.querySelector<HTMLInputElement>("[data-query-field]")!;
      await fireEvent.input(input, { target: { value: "beach" } });
      await fireEvent.keyDown(input, { key: "Enter" });
    };

    it("tells the Guest a 429 with the retry time, for either code", async () => {
      for (const code of ["rate_limited", "too_many_searches"]) {
        serverOf({ route: (c) => (c.path.endsWith("api/v1/search") ? reply({ code }, 429, { "retry-after": "17" }) : undefined) });
        const { default: App } = await import("../src/App.svelte");
        render(App);
        await search();
        expect(await screen.findByText("Too many searches, try again in 17 s")).toBeTruthy();
        cleanup();
        FakeEventSource.all = [];
      }
    });

    it("shows the sign-in page when the Server answers 401 to the Guest's search, as for a User", async () => {
      serverOf({ route: (c) => (c.path.endsWith("api/v1/search") ? reply({ code: "unauthorized" }, 401) : undefined) });
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await search();
      expect(await screen.findByLabelText("Password")).toBeTruthy();
    });
  });
});
