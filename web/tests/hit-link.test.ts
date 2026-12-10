import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { hitLink } from "../src/lib/links";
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

// index.html carries `<base href>`: the base is the app's root, not the page's own path.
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

// encodeURIComponent of "/srv/a b/#1 100%/Übung.txt"
const LINK = "/open?db=media&path=" + encodeURIComponent("/srv/a b/#1 100%/Übung.txt");

describe.skipIf(!existsSync(wasmFile))("Following a Hit link", () => {
  const stub = (opts: { databases: string[]; signedIn?: () => boolean; guest?: boolean; hits?: unknown[] }) => {
    const searches: any[] = [];
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
      const signedIn = opts.signedIn?.() ?? true;
      if (url.endsWith("api/v1/server-info")) return new Response(JSON.stringify({ name: "srv", guest_has_access: opts.guest === true }), { status: 200 });
      if (url.endsWith("api/v1/user")) {
        if (!signedIn) return new Response("{}", { status: 401 });
        return new Response(JSON.stringify(opts.guest ? { guest: true } : { username: "u", is_admin: false }), { status: 200 });
      }
      if (url.endsWith("api/v1/databases")) return new Response(JSON.stringify(opts.databases.map((name) => ({ name }))), { status: 200 });
      if (url.endsWith("api/v1/search")) {
        searches.push(JSON.parse(init!.body as string));
        return new Response(JSON.stringify({ hits: opts.hits ?? [], total: opts.hits?.length ?? 0, capped: false }), { status: 200 });
      }
      if (url.endsWith("api/v1/session")) return new Response("{}", { status: 200 });
      return new Response("[]", { status: 200 });
    });
    return searches;
  };
  const queryField = () => screen.getByRole("combobox", { name: /Search files|Dateien suchen/ }) as HTMLInputElement;

  it("opens with only that Database searched and the exact Query in the field", async () => {
    history.replaceState({}, "", LINK);
    const searches = stub({ databases: ["docs", "media"] });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await waitFor(() => expect(searches).toHaveLength(1));
    expect(searches[0].databases).toEqual(["media"]);
    expect(queryField().value).toBe(searches[0].query);
    expect(queryField().value).toContain("regex:");
    expect(queryField().value).toContain("Übung");
  });

  it("says one message when the Database is not visible, and a way into the normal window", async () => {
    history.replaceState({}, "", LINK);
    const searches = stub({ databases: ["docs"] });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByText("This Hit no longer exists or you can't see it")).toBeTruthy();
    expect(searches).toHaveLength(0);
    await fireEvent.click(screen.getByRole("button", { name: "Back to search" }));
    await waitFor(() => expect(screen.queryByText("This Hit no longer exists or you can't see it")).toBeNull());
  });

  it("says the same when the Hit is not there", async () => {
    history.replaceState({}, "", LINK);
    stub({ databases: ["media"] });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByText("This Hit no longer exists or you can't see it")).toBeTruthy();
  });

  it("goes to the sign-in page first and lands on the Hit after signing in", async () => {
    history.replaceState({}, "", LINK);
    let signedIn = false;
    const searches = stub({ databases: ["media"], signedIn: () => signedIn });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.input(await screen.findByLabelText(/Username|Benutzername/), { target: { value: "u" } });
    await fireEvent.input(screen.getByLabelText(/Password|Passwort/), { target: { value: "pw" } });
    signedIn = true;
    await fireEvent.click(screen.getByRole("button", { name: /Sign in|Anmelden/ }));
    await waitFor(() => expect(searches).toHaveLength(1));
    expect(searches[0].databases).toEqual(["media"]);
    expect(queryField().value).toBe(searches[0].query);
  });

  it("sends a Guest who cannot see the Database to the sign-in page", async () => {
    history.replaceState({}, "", LINK);
    const searches = stub({ databases: ["docs"], guest: true });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByLabelText(/Username|Benutzername/)).toBeTruthy();
    expect(searches).toHaveLength(0);
  });

  it("sends a Guest who can see the Database but not the Hit to sign-in, and the address leads back to the Hit", async () => {
    history.replaceState({}, "", LINK);
    const searches = stub({ databases: ["media"], guest: true });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByLabelText(/Username|Benutzername/)).toBeTruthy();
    expect(searches).toHaveLength(1);
    expect(location.pathname + location.search).toBe(LINK);
  });

  it("does not follow the link again when the Guest, who landed on the Hit, signs in later", async () => {
    history.replaceState({}, "", LINK);
    const hit = { database: "media", path: "/srv/a b/#1 100%/Übung.txt", type: "file", flags: {}, size: 1, mtime: 1_700_000_000, name_match_ranges: [], rank_class: "exact" };
    const searches = stub({ databases: ["media"], guest: true, hits: [hit] });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await waitFor(() => expect(searches).toHaveLength(1));
    expect(await screen.findAllByText(/Übung/)).not.toHaveLength(0);
    // the Guest's own Sign in, whatever the model did with the link
    await fireEvent.click(within(await screen.findByRole("navigation", { name: "Menu" })).getByRole("button", { name: "Sign in" }));
    expect(await screen.findByLabelText(/Username|Benutzername/)).toBeTruthy();
    expect(location.search).toBe("");
  });
});

describe.skipIf(!existsSync(wasmFile))("a copied Hit link", () => {
  it("is read back by the core's HitLink to the same Database and path", async () => {
    const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
    wasm.initSync({ module: readFileSync(wasmFile) });
    for (const [db, path] of [
      ["media", "/a.txt"],
      ["My DB&x=1", "/a&b=c?#%/ü +.txt"],
      ["d", "/日本語/\"q\" 'r'.txt"],
    ] as const) {
      const url = new URL(hitLink("https://h.example/locate64", db, path));
      expect(url.pathname).toBe("/locate64/open");
      const followed = JSON.parse(wasm.hitLinkRoute(url.search, "user", JSON.stringify([db])));
      expect(followed.link).toEqual({ database: db, published_path: path });
      expect(followed.route).toBe("open");
    }
  });
});

describe("a copied Hit link matches core's vectors", () => {
  it("is the very text core's HitLink::to_url builds (the desktop GUI's link), vector by vector", () => {
    // The same vectors crates/locate64-core/tests/hit_link.rs holds core to.
    const vectors = JSON.parse(
      readFileSync(join(process.cwd(), "../crates/locate64-core/tests/hit_link_vectors.json"), "utf8"),
    );
    expect(vectors.length).toBeGreaterThan(0);
    for (const v of vectors) expect(hitLink(v.origin, v.database, v.path)).toBe(v.url);
  });
});
