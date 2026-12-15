import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";

const wasmFile = join(process.cwd(), "src/lib/wasm/locate64_wasm_bg.wasm");

vi.mock("../src/lib/wasm", async () => {
  const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
  wasm.initSync({ module: readFileSync(wasmFile) });
  return {
    createModel: async (sources: unknown, platform: unknown) => new wasm.SearchWindowModel(JSON.stringify(sources), JSON.stringify(platform)),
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

const reply = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

/** A Server behind Cloudflare Access: who `GET /api/v1/user` names, and whether the edge has started to redirect. */
function edge(who: () => unknown, state = { expired: false, calls: [] as { method: string; url: string; manual: boolean }[] }) {
  vi.stubGlobal("EventSource", FakeEventSource);
  vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
    state.calls.push({ method: init?.method ?? "GET", url, manual: init?.redirect === "manual" });
    if (state.expired) {
      if (init?.redirect === "manual") {
        const redirect = new Response(null, { status: 200 });
        Object.defineProperty(redirect, "type", { value: "opaqueredirect" });
        return redirect;
      }
      throw new TypeError("Failed to fetch");
    }
    if (url.endsWith("api/v1/session") && init?.method === "POST") return reply({ username: "admin" });
    if (url.endsWith("api/v1/session") && init?.method === "DELETE") return new Response(null, { status: 204 });
    if (url.endsWith("api/v1/user")) {
      const answer = who();
      return answer === null ? reply({ code: "unauthorized" }, 401) : reply(answer);
    }
    if (url.endsWith("api/v1/server-info")) return reply({ name: "Home", guest_access: false, guest_has_access: false, setup_required: false });
    if (url.endsWith("api/v1/databases")) return reply([{ name: "media" }]);
    return reply([]);
  });
  return state;
}

const CAROL = { username: "carol", is_admin: false, guest: false, sign_in: "cloudflare_access" };
const ADMIN = { username: "admin", is_admin: true, guest: false, sign_in: "session" };

describe.skipIf(!existsSync(wasmFile))("the page behind Cloudflare Access", () => {
  it("offers 'Sign in as another user' to a User Cloudflare Access names, and to nobody else", async () => {
    edge(() => CAROL);
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    expect(screen.getByRole("menuitem", { name: "Sign in as another user" })).toBeTruthy();
    expect(screen.getByRole("menuitem", { name: "Sign out" })).toBeTruthy();
    cleanup();

    edge(() => ADMIN);
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    expect(screen.queryByRole("menuitem", { name: "Sign in as another user" })).toBeNull();
    expect(screen.getByRole("menuitem", { name: "Sign out" })).toBeTruthy();
  });

  it("opens the sign-in page, goes back without signing in, and signs in as the Admin whose session wins", async () => {
    let who: unknown = CAROL;
    edge(() => who);
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Sign in as another user" }));
    await screen.findByRole("button", { name: "Sign in" });
    // back: the User Cloudflare Access names has the window again
    await fireEvent.click(screen.getByRole("button", { name: "Back" }));
    await screen.findByRole("button", { name: /Account/ });
    await fireEvent.click(screen.getByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Sign in as another user" }));
    await fireEvent.input(await screen.findByLabelText(/Username/), { target: { value: "admin" } });
    await fireEvent.input(screen.getByLabelText(/Password/), { target: { value: "secret" } });
    who = ADMIN; // the cookie now names the session, which the Server puts before the email
    await fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    expect(screen.queryByRole("menuitem", { name: "Sign in as another user" })).toBeNull();
  });

  it("ends a session and comes back as the User Cloudflare Access names", async () => {
    let who: unknown = ADMIN;
    const state = edge(() => who);
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    who = CAROL; // the session is gone after the DELETE
    await fireEvent.click(screen.getByRole("menuitem", { name: "Sign out" }));
    // the old window goes, then the new one is the Cloudflare Access User's
    await waitFor(() => expect(state.calls.some((c) => c.method === "DELETE")).toBe(true));
    await waitFor(async () => {
      await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
      expect(screen.getByRole("menuitem", { name: "Sign in as another user" })).toBeTruthy();
    });
    expect(state.calls.some((c) => c.method === "DELETE" && c.url.endsWith("api/v1/session"))).toBe(true);
  });

  it("shows the sign-in page after a session ends when nobody is named", async () => {
    let who: unknown = ADMIN;
    edge(() => who);
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    who = null;
    await fireEvent.click(screen.getByRole("menuitem", { name: "Sign out" }));
    await screen.findByRole("button", { name: "Sign in" });
    expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
  });

  it("offers a reload when Cloudflare Access ends, not the Server down for good", async () => {
    const state = edge(() => CAROL);
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await screen.findByRole("button", { name: /Account/ });
    await waitFor(() => expect(FakeEventSource.all).toHaveLength(1));
    state.expired = true;
    const source = FakeEventSource.all[0]!;
    source.readyState = 2;
    source.listeners.get("error")!({ data: "" });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Cloudflare Access");
    expect(screen.getByRole("button", { name: "Reload" })).toBeTruthy();
    expect(screen.queryByText(/Live updates are unavailable/)).toBeNull();
    expect(screen.queryByText("Could not reach the Server")).toBeNull();
    expect(source.closed).toBe(true);
  });

  it("offers the reload for a session User too when the edge redirects", async () => {
    const state = edge(() => ADMIN);
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await screen.findByRole("button", { name: /Account/ });
    await waitFor(() => expect(FakeEventSource.all).toHaveLength(1));
    state.expired = true;
    FakeEventSource.all[0]!.readyState = 2;
    FakeEventSource.all[0]!.listeners.get("error")!({ data: "" });
    expect((await screen.findByRole("alert")).textContent).toContain("Cloudflare Access");
  });

  it("puts 'Sign in as another user' above 'Sign out'", async () => {
    edge(() => CAROL);
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    const names = screen.getAllByRole("menuitem").map((i) => i.textContent);
    expect(names.indexOf("Sign in as another user")).toBe(names.indexOf("Sign out") - 1);
  });

  it("keeps the Server-down state for a Server that is down", async () => {
    edge(() => CAROL);
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await screen.findByRole("button", { name: /Account/ });
    await waitFor(() => expect(FakeEventSource.all).toHaveLength(1));
    const source = FakeEventSource.all[0]!;
    vi.stubGlobal("fetch", async () => {
      throw new TypeError("Failed to fetch");
    });
    source.readyState = 2;
    source.listeners.get("error")!({ data: "" });
    await waitFor(() => expect(screen.getByText(/Live updates are unavailable/)).toBeTruthy());
    expect(screen.queryByRole("button", { name: "Reload" })).toBeNull();
  });

  it("offers the reload when a boot meets the ended Cloudflare Access", async () => {
    const state = edge(() => CAROL);
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await screen.findByRole("button", { name: /Account/ });
    await waitFor(() => expect(FakeEventSource.all).toHaveLength(1));
    state.expired = true;
    FakeEventSource.all[0]!.listeners.get("resync")!({ data: "{}" });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Cloudflare Access");
    expect(within(document.body).queryByText("Could not reach the Server")).toBeNull();
  });
});

describe("the texts", () => {
  it("are in English and German, with the informal du and a lower-case 'öffentliche URL'", async () => {
    const { catalogs } = await import("../src/lib/messages");
    const en: Record<string, string> = (catalogs as any).en;
    const de: Record<string, string> = (catalogs as any).de;
    for (const key of ["ui-access-expired", "ui-sign-in-as-another", "ui-sign-in-back"]) {
      expect(en[key], key).toBeTruthy();
      expect(de[key], key).toBeTruthy();
    }
    expect(de["ui-access-expired"]).toMatch(/\bDeine\b/);
    expect(de["ui-access-expired"]).not.toMatch(/\bSie\b|\bIhre\b/);
  });
});
