import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";

const navigations = vi.hoisted(() => [] as string[]);
const platforms = vi.hoisted(() => [] as any[]);
const wasmFile = join(process.cwd(), "src/lib/wasm/locate64_wasm_bg.wasm");

vi.mock("../src/lib/wasm", async () => {
  const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
  wasm.initSync({ module: readFileSync(wasmFile) });
  return {
    createModel: async (sources: unknown, platform: unknown) => (platforms.push(platform), new wasm.SearchWindowModel(JSON.stringify(sources), JSON.stringify(platform))),
    createSettingsModel: async (platform: unknown) => new wasm.SettingsWindowModel(JSON.stringify(platform)),
    loadTransformPresets: async () => JSON.parse(wasm.transformPresets()),
    hitLinkRoute: async (query: string, access: string, databases: string[]) => JSON.parse(wasm.hitLinkRoute(query, access, JSON.stringify(databases))),
  };
});

vi.mock("../src/lib/navigate", () => ({ navigate: (url: string) => navigations.push(url) }));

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
  sessionStorage.clear();
  vi.restoreAllMocks();
  FakeEventSource.all = [];
  navigations.length = 0;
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


// index.html carries `<base href>`: the base is not the page's own path
document.head.append(Object.assign(document.createElement("base"), { href: "http://localhost:3000/" }));

const oidc = { sign_in_methods: ["password", "oidc"], guest_has_access: false, guest_access: false };
const loginOf = (ret: string) => `http://localhost:3000/api/v1/oidc/login?return=${encodeURIComponent(ret)}`;

describe.skipIf(!existsSync(wasmFile))("Web sign-in with OIDC", () => {
  it("goes to the provider at once when signed out, returning to the current location", async () => {
    serverOf({ info: oidc });
    history.replaceState({}, "", "/?q=cat");
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await waitFor(() => expect(navigations).toEqual([loginOf("/?q=cat")]));
    expect(screen.queryByLabelText("Password")).toBeNull();
  });

  it("carries a Hit link through the sign-in", async () => {
    serverOf({ info: oidc });
    history.replaceState({}, "", "/open?db=media&path=%2Fpics%2FBeach.jpg");
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await waitFor(() => expect(navigations).toEqual([loginOf("/open?db=media&path=%2Fpics%2FBeach.jpg")]));
  });

  it("shows the password form for ?sign-in=password", async () => {
    serverOf({ info: oidc });
    history.replaceState({}, "", "/?sign-in=password");
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByLabelText("Password")).toBeTruthy();
    expect(navigations).toEqual([]);
  });

  it("shows the setup page, no redirect, while setup is required", async () => {
    serverOf({ info: { ...oidc, setup_required: true } });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByLabelText("Setup token")).toBeTruthy();
    expect(navigations).toEqual([]);
  });

  it("shows the message and a Sign in button, no redirect, after a failed sign-in, and drops the parameter", async () => {
    serverOf({ info: oidc });
    history.replaceState({}, "", "/?sign-in-error=oidc_user_not_allowed");
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByRole("alert")).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toMatch(/not allowed/i);
    expect(screen.queryByLabelText("Password")).toBeNull();
    expect(location.search).toBe("");
    expect(navigations).toEqual([]);
    await fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect(navigations).toEqual([loginOf("/")]);
  });

  it("goes to the provider when the Guest asks to sign in", async () => {
    serverOf({ info: { ...oidc, guest_has_access: true, guest_access: true } });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Sign in" }));
    await waitFor(() => expect(navigations).toEqual([loginOf("/")]));
  });

  it("does not redirect after a sign-out: one Sign in button and no fields, which starts the redirect", async () => {
    const { state } = serverOf({ info: oidc });
    state.signedIn = true;
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Sign out" }));
    const button = await screen.findByRole("button", { name: "Sign in" });
    expect(screen.queryByLabelText("Password")).toBeNull();
    expect(navigations).toEqual([]);
    await fireEvent.click(button);
    expect(navigations).toEqual([loginOf("/")]);
  });

  it("shows the Sign in button, no redirect, when the provider sent the browser back to ?signed-out, and drops the parameter", async () => {
    serverOf({ info: oidc });
    history.replaceState({}, "", "/?signed-out");
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByRole("button", { name: "Sign in" })).toBeTruthy();
    expect(screen.queryByLabelText("Password")).toBeNull();
    expect(navigations).toEqual([]);
    expect(location.search).toBe("");
  });

  it("goes to the provider's logout address after the sign-out answers with one", async () => {
    const logout = "https://idp.example/end-session/?id_token_hint=x";
    const { state } = serverOf({
      info: oidc,
      route: (c) => (c.path.endsWith("api/v1/session") && c.method === "DELETE" ? reply({ logout_url: logout }) : undefined),
    });
    state.signedIn = true;
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Sign out" }));
    await waitFor(() => expect(navigations).toEqual([logout]));
  });

  it("keeps the password form without OIDC", async () => {
    serverOf({ info: { guest_has_access: false, guest_access: false } });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByLabelText("Password")).toBeTruthy();
    expect(navigations).toEqual([]);
  });

  it("shows a failed sign-in as a notice in the Guest's window and drops the parameter", async () => {
    serverOf({ info: { ...oidc, guest_has_access: true, guest_access: true } });
    history.replaceState({}, "", "/?sign-in-error=oidc_denied");
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByText("Guest")).toBeTruthy();
    expect(await screen.findByText(/refused the sign-in/)).toBeTruthy();
    expect(location.search).toBe("");
    expect(navigations).toEqual([]);
  });

  it("does not start a second login when one started a moment ago and the User is still signed out", async () => {
    serverOf({ info: oidc });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await waitFor(() => expect(navigations).toHaveLength(1));
    cleanup();
    navigations.length = 0;
    render(App);
    expect(await screen.findByRole("button", { name: "Sign in" })).toBeTruthy();
    expect(screen.getByRole("alert")).toBeTruthy();
    expect(screen.queryByLabelText("Password")).toBeNull();
    expect(navigations).toEqual([]);
  });

  it("goes to the provider again once the marker is old", async () => {
    serverOf({ info: oidc });
    sessionStorage.setItem("locate64:oidc-login-started", String(Date.now() - 120_000));
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await waitFor(() => expect(navigations).toHaveLength(1));
  });

  it("lets a Guest's own Sign in redirect right after a failed sign-in came back", async () => {
    serverOf({ info: { ...oidc, guest_has_access: true, guest_access: true } });
    sessionStorage.setItem("locate64:oidc-login-started", String(Date.now()));
    history.replaceState({}, "", "/?sign-in-error=oidc_denied");
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await screen.findByText("Guest");
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Sign in" }));
    await waitFor(() => expect(navigations).toEqual([loginOf("/")]));
  });
});
