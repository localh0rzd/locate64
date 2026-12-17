import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { PHONE_QUERY } from "../src/lib/platform";
import { Host } from "../src/lib/host";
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

const hit = (database: string, path: string) => ({ database, path, name: path.split("/").at(-1), type: "file", flags: {}, size: 1, mtime: 1_700_000_000, name_match_ranges: [], rank_class: "exact" });
const queryField = () => screen.getByRole("combobox", { name: /Search files/ }) as HTMLInputElement;
const startPanel = () => screen.queryByRole("region", { name: "Start" });
const viewer = () => screen.queryByRole("dialog", { name: "a.jpg" });
const type = (q: string) => fireEvent.input(queryField(), { target: { value: q } });
const settle = () => new Promise((r) => setTimeout(r, 450));
const goBack = async () => {
  history.back();
  await settle();
};

describe.skipIf(!existsSync(wasmFile))("Back and Forward through the Navigation history", () => {
  const server = (state: { user: object | null } = { user: { username: "u", is_admin: false } }) => {
    const searches: any[] = [];
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
      const path = new URL(url).pathname;
      if (path.endsWith("api/v1/server-info")) return new Response(JSON.stringify({ name: "srv", guest_access: false, sign_in_methods: ["password"] }), { status: 200 });
      if (path.endsWith("api/v1/session") && init?.method === "POST") {
        state.user = { username: "bob", is_admin: false };
        return new Response("{}", { status: 200 });
      }
      if (path.endsWith("api/v1/session")) {
        state.user = null;
        return new Response("{}", { status: 200 });
      }
      if (path.endsWith("api/v1/user")) return state.user ? new Response(JSON.stringify(state.user), { status: 200 }) : new Response("{}", { status: 401 });
      if (path.endsWith("api/v1/databases")) return new Response(JSON.stringify([{ name: "media" }, { name: "docs" }]), { status: 200 });
      if (path.endsWith("api/v1/search")) {
        searches.push(JSON.parse(init!.body as string));
        const hits = [hit("media", "/pics/a.jpg"), hit("media", "/pics/b.jpg")];
        return new Response(JSON.stringify({ hits, total: hits.length, capped: false }), { status: 200 });
      }
      return new Response("[]", { status: 200 });
    });
    return searches;
  };
  const open = async () => {
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await screen.findByRole("combobox", { name: /Search files/ });
  };
  const focusFirstHit = async () => {
    await waitFor(() => expect(document.querySelector(".scroller [role=option]")).not.toBeNull());
    const row = document.querySelector<HTMLElement>(".scroller [role=option]")!;
    await fireEvent.click(row);
    return row;
  };

  it("pushes one entry when typing leaves the Start panel, only replaces after, and Back returns to the Start panel", async () => {
    const searches = server();
    const push = vi.spyOn(history, "pushState");
    await open();
    expect(startPanel()).not.toBeNull();
    for (const q of ["c", "ca", "cat"]) await type(q);
    expect(push).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(searches.length).toBeGreaterThan(0));
    await settle();
    expect(location.hash).toBe("#q=cat");
    const before = searches.length;
    await goBack();
    await waitFor(() => expect(startPanel()).not.toBeNull());
    expect(queryField().value).toBe("");
    expect(location.hash).toBe("");
    expect(searches.length).toBe(before);
    expect(JSON.parse(localStorage.getItem("locate64:/:history") ?? "[]")).toEqual([]);
  });

  it("brings the Query and the focused Hit back with Forward", async () => {
    const searches = server();
    await open();
    await type("jpg");
    await focusFirstHit();
    await settle();
    expect(location.hash).toContain("hit=media:/pics/a.jpg");
    await goBack();
    await waitFor(() => expect(startPanel()).not.toBeNull());
    history.forward();
    await waitFor(() => expect(queryField().value).toBe("jpg"));
    await waitFor(() => expect(document.querySelector(".scroller [role=option]")!.getAttribute("aria-selected")).toBe("true"));
    expect(searches.at(-1).query).toBe("jpg");
    await settle();
    expect(location.hash).toContain("hit=media:/pics/a.jpg");
  });

  it("opens the Viewer with a push, closes it on Back without a new search, and goes back on its close button", async () => {
    const searches = server();
    const push = vi.spyOn(history, "pushState");
    await open();
    await type("jpg");
    const row = await focusFirstHit();
    await settle();
    expect(push).toHaveBeenCalledTimes(1);
    await fireEvent.keyDown(row, { key: "Enter" });
    await waitFor(() => expect(viewer()).not.toBeNull());
    expect(push).toHaveBeenCalledTimes(2);
    const searched = searches.length;
    await goBack();
    await waitFor(() => expect(viewer()).toBeNull());
    expect(queryField().value).toBe("jpg");
    expect(searches.length).toBe(searched);
    // the Viewer again, then its close button: that goes back too
    history.forward();
    await waitFor(() => expect(viewer()).not.toBeNull());
    await fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(viewer()).toBeNull());
    await settle();
    expect(queryField().value).toBe("jpg");
    await goBack();
    await waitFor(() => expect(startPanel()).not.toBeNull());
    expect(viewer()).toBeNull();
  });

  it("goes back when the Query is cleared and this window added the Start panel entry", async () => {
    server();
    const back = vi.spyOn(history, "back");
    await open();
    await type("cat");
    await settle();
    await type("");
    await waitFor(() => expect(startPanel()).not.toBeNull());
    expect(back).toHaveBeenCalledTimes(1);
    await settle();
    expect(location.hash).toBe("");
    expect(queryField().value).toBe("");
  });

  it("only replaces the entry when the page loaded on a Query and the Query is cleared", async () => {
    history.replaceState({}, "", "/#q=cat");
    server();
    const back = vi.spyOn(history, "back");
    const push = vi.spyOn(history, "pushState");
    await open();
    await waitFor(() => expect(queryField().value).toBe("cat"));
    await type("");
    await waitFor(() => expect(startPanel()).not.toBeNull());
    await settle();
    expect(back).not.toHaveBeenCalled();
    expect(push).not.toHaveBeenCalled();
    expect(location.hash).toBe("");
  });

  it("shows the Query in the field after Back and Forward, also when the field was left", async () => {
    server();
    await open();
    queryField().focus();
    await type("photo");
    await settle();
    queryField().blur();
    await goBack();
    await waitFor(() => expect(startPanel()).not.toBeNull());
    expect(queryField().value).toBe("");
    history.forward();
    await waitFor(() => expect(queryField().value).toBe("photo"));
  });

  it("does not change the view settings on Back", async () => {
    server();
    await open();
    await type("jpg");
    await settle();
    const preview = () => screen.getByRole("button", { name: "Preview" });
    const was = preview().getAttribute("aria-pressed");
    await fireEvent.click(preview());
    expect(preview().getAttribute("aria-pressed")).not.toBe(was);
    const now = preview().getAttribute("aria-pressed");
    await goBack();
    await waitFor(() => expect(startPanel()).not.toBeNull());
    expect(preview().getAttribute("aria-pressed")).toBe(now);
    history.forward();
    await waitFor(() => expect(queryField().value).toBe("jpg"));
    expect(preview().getAttribute("aria-pressed")).toBe(now);
  });

  it("restores nothing for the entries of a principal who signed out, and clears the address", async () => {
    const state = { user: { username: "alice", is_admin: false } as object | null };
    const searches = server(state);
    await open();
    await type("secret");
    const row = await focusFirstHit();
    await settle();
    await fireEvent.keyDown(row, { key: "Enter" });
    await waitFor(() => expect(viewer()).not.toBeNull());
    await fireEvent.click(screen.getByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Sign out" }));
    await screen.findByLabelText("Password");
    expect(location.hash).toBe("");
    const searched = searches.length;
    // the Query entry of Alice, then the Start panel entry below it
    await goBack();
    expect(history.state?.principal).toBeUndefined();
    expect(location.hash).toBe("");
    await goBack();
    expect(location.hash).toBe("");
    expect(screen.queryByRole("combobox", { name: /Search files/ })).toBeNull();
    expect(searches.length).toBe(searched);
  });

  it("restores an entry that records no principal after signing in", async () => {
    history.replaceState({}, "", "/#q=typed");
    const searches = server({ user: null });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.input(await screen.findByLabelText("Username"), { target: { value: "bob" } });
    await fireEvent.input(screen.getByLabelText("Password"), { target: { value: "pw" } });
    await fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    await waitFor(() => expect(queryField().value).toBe("typed"));
    expect(searches.length).toBeGreaterThan(0);
    expect(new Set(searches.map((q) => q.query))).toEqual(new Set(["typed"]));
  });

  it("opens a phone sheet with one push, and Back closes it", async () => {
    vi.stubGlobal("matchMedia", (q: string) => ({ matches: q === PHONE_QUERY, media: q, addEventListener() {}, removeEventListener() {} }));
    server();
    const push = vi.spyOn(history, "pushState");
    await open();
    await type("jpg");
    await settle();
    expect(push).toHaveBeenCalledTimes(1);
    await fireEvent.click(screen.getByRole("button", { name: "Preview" }));
    await screen.findByRole("dialog", { name: "Preview" });
    expect(push).toHaveBeenCalledTimes(2);
    await goBack();
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Preview" })).toBeNull());
    expect(queryField().value).toBe("jpg");
  });

  it("opens and closes Settings as before, and Back past it reaches the search window's entries", async () => {
    server();
    await open();
    await type("jpg");
    await settle();
    const send = vi.spyOn(Host.prototype, "send");
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Account…" }));
    await screen.findByRole("navigation", { name: "Settings categories" });
    expect(location.pathname).toBe("/settings");
    await fireEvent.click(screen.getByRole("button", { name: /Back|Close/ }));
    await waitFor(() => expect(location.pathname).toBe("/"));
    await waitFor(() => expect(queryField().value).toBe("jpg"));
    await settle();
    // closing the dialog shows the window already: the model is not taken to the entry
    expect(send.mock.calls.some(([e]) => typeof e === "object" && e !== null && "WindowStateNavigated" in e)).toBe(false);
    await goBack();
    await waitFor(() => expect(startPanel()).not.toBeNull());
    expect(location.pathname).toBe("/");
  });
});
