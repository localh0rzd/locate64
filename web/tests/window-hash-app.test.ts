import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const wasmFile = join(process.cwd(), "src/lib/wasm/locate64_wasm_bg.wasm");

vi.mock("../src/lib/wasm", async () => {
  const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
  wasm.initSync({ module: readFileSync(wasmFile) });
  return {
    createModel: async (sources: unknown, platform: unknown) =>
      new wasm.SearchWindowModel(JSON.stringify(sources), JSON.stringify(platform)),
    createSettingsModel: async (platform: unknown) => new wasm.SettingsWindowModel(JSON.stringify(platform)),
    loadTransformPresets: async () => JSON.parse(wasm.transformPresets()),
    hitLinkRoute: async (query: string, access: string, databases: string[]) =>
      JSON.parse(wasm.hitLinkRoute(query, access, JSON.stringify(databases))),
  };
});

class FakeEventSource {
  readyState = 1;
  constructor(public url: string) {}
  addEventListener() {}
  close() {}
}

beforeEach(() => {
  const base = document.createElement("base");
  base.href = location.origin + "/";
  document.head.appendChild(base);
});

afterEach(() => {
  document.querySelector("base")?.remove();
  cleanup();
  history.replaceState({}, "", "/");
  localStorage.clear();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const hit = (database: string, path: string) => ({ database, path, type: "file", flags: {}, size: 1, mtime: 1_700_000_000, name_match_ranges: [], rank_class: "exact" });
const PICTURE = "/pics/a.jpg";
const queryField = () => screen.getByRole("combobox", { name: /Search files/ }) as HTMLInputElement;

describe.skipIf(!existsSync(wasmFile))("the Window state in the address hash", () => {
  const stub = (opts: { admin?: boolean } = {}) => {
    const searches: any[] = [];
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
      if (url.endsWith("api/v1/server-info")) return new Response(JSON.stringify({ name: "srv" }), { status: 200 });
      if (url.endsWith("api/v1/user")) return new Response(JSON.stringify({ username: "u", is_admin: opts.admin === true }), { status: 200 });
      if (url.endsWith("api/v1/databases")) return new Response(JSON.stringify([{ name: "media" }, { name: "docs" }]), { status: 200 });
      if (url.endsWith("api/v1/search")) {
        const body = JSON.parse(init!.body as string);
        searches.push(body);
        const hits = [hit("media", PICTURE), hit("media", "/pics/b.jpg")];
        return new Response(JSON.stringify({ hits, total: hits.length, capped: false }), { status: 200 });
      }
      if (url.endsWith("api/v1/session")) return new Response("{}", { status: 200 });
      return new Response("[]", { status: 200 });
    });
    return searches;
  };

  it("writes the hash once after a quiet moment, with replaceState; leaving the Start panel is the one push", async () => {
    const searches = stub();
    const replace = vi.spyOn(history, "replaceState");
    const push = vi.spyOn(history, "pushState");
    const { default: App } = await import("../src/App.svelte");
    render(App);
    const field = await screen.findByRole("combobox", { name: /Search files/ });
    replace.mockClear();
    for (const q of ["c", "ca", "cat"]) await fireEvent.input(field, { target: { value: q } });
    expect(replace).not.toHaveBeenCalled();
    await waitFor(() => expect(location.hash).toBe("#q=cat"), { timeout: 2000 });
    expect(replace).toHaveBeenCalledTimes(1);
    expect(push).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(searches.at(-1)?.query).toBe("cat"));
  });

  it("restores the Query, Sources, focused Hit and Viewer from the hash, and keeps the hash", async () => {
    history.replaceState({}, "", "/#q=jpg&src=media&hit=media:/pics/a.jpg&viewer=1");
    const searches = stub();
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await waitFor(() => expect(searches.length).toBeGreaterThan(0));
    expect(searches[0].query).toBe("jpg");
    expect(searches[0].databases).toEqual(["media"]);
    expect(queryField().value).toBe("jpg");
    const viewer = await screen.findByRole("dialog", { name: "a.jpg" });
    expect(viewer).toBeTruthy();
    // the restored window writes the same fragment back: nothing is lost after the quiet moment
    await new Promise((r) => setTimeout(r, 600));
    expect(location.hash).toBe("#q=jpg&src=media&hit=media:/pics/a.jpg&viewer=1");
    expect(JSON.parse(localStorage.getItem("locate64:/:history") ?? "[]")).toEqual([]);
  });

  it("restores the Settings category on the settings route", async () => {
    history.replaceState({}, "", "/settings#q=x&cat=web-links");
    stub();
    const { default: App } = await import("../src/App.svelte");
    render(App);
    const nav = within(await screen.findByRole("navigation", { name: "Settings categories" }));
    expect(nav.getByRole("button", { name: "Opening files" }).getAttribute("aria-current")).toBe("true");
    expect(queryField().value).toBe("x");
  });

  it("follows a Hit link instead of the hash, then lives at the root path with the new window's hash", async () => {
    history.replaceState({}, "", "/open?db=media&path=" + encodeURIComponent(PICTURE) + "#q=old&src=docs");
    const searches = stub();
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await waitFor(() => expect(searches.length).toBeGreaterThan(0));
    expect(searches[0].databases).toEqual(["media"]);
    expect(queryField().value).not.toBe("old");
    await waitFor(() => expect(location.pathname).toBe("/"));
    await waitFor(() => expect(location.hash).toContain("src=media"), { timeout: 2000 });
    expect(location.hash).not.toContain("old");
    expect(location.search).toBe("");
  });

  it("keeps the hash through opening and closing Settings, and clears it on sign-out", async () => {
    history.replaceState({}, "", "/#q=jpg&src=media");
    stub();
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await screen.findByRole("combobox", { name: /Search files/ });
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Account…" }));
    await screen.findByRole("navigation", { name: "Settings categories" });
    expect(location.pathname).toBe("/settings");
    expect(location.hash).toContain("q=jpg&src=media");
    await fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
    await waitFor(() => expect(location.pathname).toBe("/"));
    await new Promise((r) => setTimeout(r, 600));
    expect(location.hash).toBe("#q=jpg&src=media");
    await fireEvent.click(screen.getByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Sign out" }));
    await waitFor(() => expect(screen.queryByRole("combobox", { name: /Search files/ })).toBeNull());
    expect(location.hash).toBe("");
    expect(location.pathname).toBe("/");
    await new Promise((r) => setTimeout(r, 600));
    expect(location.hash).toBe("");
  });

  describe("with a Server that changes under the window", () => {
    class ListeningSource {
      static all: ListeningSource[] = [];
      readyState = 1;
      closed = false;
      listeners = new Map<string, (e: { data: string }) => void>();
      constructor(public url: string) {
        ListeningSource.all.push(this);
      }
      addEventListener(name: string, l: (e: { data: string }) => void) {
        this.listeners.set(name, l);
      }
      close() {
        this.closed = true;
      }
    }
    const resync = () => ListeningSource.all.filter((e) => !e.closed).at(-1)!.listeners.get("resync")!({ data: "{}" });
    const server = (state: { user: object | null; searchStatus?: number }) => {
      const searches: any[] = [];
      ListeningSource.all = [];
      vi.stubGlobal("EventSource", ListeningSource);
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        const path = new URL(url).pathname;
        if (path.endsWith("api/v1/server-info")) return new Response(JSON.stringify({ name: "srv", guest_access: true, guest_has_access: true, sign_in_methods: ["password"] }), { status: 200 });
        if (path.endsWith("api/v1/session") && init?.method === "POST") {
          state.user = { username: "alice", is_admin: false };
          return new Response("{}", { status: 200 });
        }
        if (path.endsWith("api/v1/user")) return state.user ? new Response(JSON.stringify(state.user), { status: 200 }) : new Response("{}", { status: 401 });
        if (path.endsWith("api/v1/databases")) return new Response(JSON.stringify([{ name: "media" }, { name: "docs" }]), { status: 200 });
        if (path.endsWith("api/v1/search")) {
          searches.push(JSON.parse(init!.body as string));
          if (state.searchStatus === 401) return new Response("{}", { status: 401 });
          return new Response(JSON.stringify({ hits: [], total: 0, capped: false }), { status: 200 });
        }
        return new Response("[]", { status: 200 });
      });
      return searches;
    };

    it("keeps the hash when the session ends under the window, so that signing in lands on the same window", async () => {
      history.replaceState({}, "", "/#q=jpg&src=media");
      server({ user: { username: "alice", is_admin: false }, searchStatus: 401 });
      const { default: App } = await import("../src/App.svelte");
      render(App);
      expect(await screen.findByLabelText("Password")).toBeTruthy();
      await new Promise((r) => setTimeout(r, 600));
      expect(location.hash).toBe("#q=jpg&src=media");
    });

    it("runs the Query typed just before a resync, not the older hash", async () => {
      const searches = server({ user: { username: "alice", is_admin: false } });
      const { default: App } = await import("../src/App.svelte");
      render(App);
      const field = await screen.findByRole("combobox", { name: /Search files/ });
      await fireEvent.input(field, { target: { value: "abc" } });
      const before = searches.length;
      resync();
      await waitFor(() => expect(searches.length).toBeGreaterThan(before));
      expect(searches.at(-1).query).toBe("abc");
      expect(queryField().value).toBe("abc");
    });

    it("does not restore the hash for another principal after a resync", async () => {
      history.replaceState({}, "", "/#q=secret&src=media");
      const state = { user: { username: "alice", is_admin: false } as object | null };
      const searches = server(state);
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await waitFor(() => expect(searches).toHaveLength(1));
      state.user = { username: "bob", is_admin: false };
      resync();
      await screen.findByRole("button", { name: /Account: bob/ });
      await new Promise((r) => setTimeout(r, 600));
      expect(searches).toHaveLength(1);
      expect(queryField().value).toBe("");
      expect(location.hash).not.toContain("secret");
    });

    it("does not give a Guest's hash to the User who signs in with a password", async () => {
      history.replaceState({}, "", "/#q=guestq&src=media");
      const state = { user: { guest: true } as object | null };
      const searches = server(state);
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await waitFor(() => expect(searches.map((q) => q.query)).toEqual(["guestq"]));
      await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Sign in" }));
      await fireEvent.input(await screen.findByLabelText("Username"), { target: { value: "alice" } });
      await fireEvent.input(screen.getByLabelText("Password"), { target: { value: "pw" } });
      await fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
      await screen.findByRole("button", { name: /Account: alice/ });
      await new Promise((r) => setTimeout(r, 600));
      expect(searches.map((q) => q.query)).toEqual(["guestq"]);
      expect(queryField().value).toBe("");
      expect(location.hash).toBe("");
    });
  });

  it("rewrites the hash when Settings, loaded directly at its route, is closed to the search window", async () => {
    history.replaceState({}, "", "/settings#q=jpg&cat=web-links");
    stub();
    const push = vi.spyOn(history, "pushState");
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await screen.findByRole("navigation", { name: "Settings categories" });
    await fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
    await waitFor(() => expect(location.pathname).toBe("/"));
    expect(push).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(location.hash).toBe("#q=jpg"), { timeout: 2000 });
  });
});
