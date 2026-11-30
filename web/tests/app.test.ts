import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { existsSync } from "node:fs";

const wasmFile = join(process.cwd(), "src/lib/wasm/locate64_wasm_bg.wasm");

vi.mock("../src/lib/wasm", async () => {
  const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
  wasm.initSync({ module: readFileSync(wasmFile) });
  return {
    createModel: async (sources: unknown, platform: unknown) =>
      new wasm.SearchWindowModel(JSON.stringify(sources), JSON.stringify(platform)),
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
  delete (navigator as any).clipboard;
  delete document.documentElement.dataset.scheme;
  FakeEventSource.all = [];
  vi.unstubAllGlobals();
});

describe.skipIf(!existsSync(wasmFile))("App boot", () => {
  it("keeps one window when boots overlap: a stale boot is dropped and the old host is closed", async () => {
    vi.stubGlobal("EventSource", FakeEventSource);
    let userCalls = 0;
    const gates: (() => void)[] = [];
    vi.stubGlobal("fetch", async (url: string) => {
      if (url.endsWith("api/v1/user")) {
        userCalls++;
        // the later boots wait, so that they overlap
        if (userCalls > 1) await new Promise<void>((r) => gates.push(r));
        return new Response(JSON.stringify({ username: "u", is_admin: false }), { status: 200 });
      }
      if (url.endsWith("api/v1/databases")) return new Response(JSON.stringify([{ name: "media" }]), { status: 200 });
      return new Response("[]", { status: 200 });
    });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await waitFor(() => expect(FakeEventSource.all).toHaveLength(1));
    const resync = () => FakeEventSource.all.find((s) => !s.closed)!.listeners.get("resync")!({ data: "{}" });
    resync(); // boot 2 starts and waits
    await waitFor(() => expect(userCalls).toBe(2));
    resync(); // the first window is still up: a third boot overlaps the second
    await waitFor(() => expect(userCalls).toBe(3));
    gates.forEach((release) => release());
    await waitFor(() => expect(FakeEventSource.all.filter((s) => !s.closed)).toHaveLength(1));
    await new Promise((r) => setTimeout(r, 50));
    // exactly one stream is open, and every other host was closed
    expect(FakeEventSource.all.filter((s) => !s.closed)).toHaveLength(1);
  });

  const api = (url: string) => {
    if (url.endsWith("api/v1/user")) return new Response(JSON.stringify({ username: "u", is_admin: false }), { status: 200 });
    if (url.endsWith("api/v1/databases")) return new Response(JSON.stringify([{ name: "media" }]), { status: 200 });
    if (url.endsWith("api/v1/tokens")) return new Response(JSON.stringify([{ id: 4, name: "laptop", created: 1_700_000_000 }]), { status: 200 });
    return new Response("[]", { status: 200 });
  };

  it("opens the settings page from the User menu, at its own route, and goes back to the search window", async () => {
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string) => api(url));
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "API tokens" }));
    expect(await screen.findByRole("heading", { name: "Settings" })).toBeTruthy();
    expect(location.pathname).toBe("/settings");
    expect(await screen.findByText("laptop")).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: /Back/ }));
    expect(await screen.findByRole("button", { name: /Account/ })).toBeTruthy();
    expect(location.pathname).toBe("/");
  });

  it("opens straight at the settings route when the page is loaded there", async () => {
    history.replaceState({}, "", "/settings");
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string) => api(url));
    const { default: App } = await import("../src/App.svelte");
    render(App);
    expect(await screen.findByRole("heading", { name: "Settings" })).toBeTruthy();
  });

  it("applies the theme the model resolves, from the stored preferences, on every page", async () => {
    localStorage.setItem("locate64:/:preferences", JSON.stringify({ theme: "Dark", history_limit: null }));
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string) => api(url));
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await screen.findByRole("button", { name: /Account/ });
    expect(document.documentElement.dataset.scheme).toBe("dark");
  });

  it("carries a language picked in Settings over to the search window", async () => {
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string) => api(url));
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "API tokens" }));
    await fireEvent.change(await screen.findByLabelText("Language"), { target: { value: "de" } });
    await fireEvent.click(await screen.findByRole("button", { name: /Zurück/ }));
    const picker = (await screen.findByLabelText("Sprache")) as HTMLSelectElement;
    expect(picker.value).toBe("de");
    expect(localStorage.getItem("locate64:/:language")).toBe('"de"');
  });

  const searchApi = (url: string) => {
    if (url.endsWith("api/v1/search")) {
      const hit = { database: "media", path: "/pics/Beach.jpg", name: "Beach.jpg", type: "file", flags: {}, size: 2048, mtime: 1_700_000_000, name_match_ranges: [[0, 5]], rank_class: "prefix" };
      return new Response(JSON.stringify({ result_id: null, offset: 0, hits: [hit], total: 1, capped: false }), { status: 200 });
    }
    return api(url);
  };

  async function copyPathOfBeach(copied: string[]) {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (t: string) => void copied.push(t) } });
    await fireEvent.input(await screen.findByLabelText("Search files…"), { target: { value: "beach" } });
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }), { timeout: 3000 });
    await fireEvent.click(document.querySelector<HTMLElement>(".scroller [role=option]")!);
    await fireEvent.click(screen.getByRole("button", { name: "Copy path" }));
  }

  it("applies the Remap rules kept in Settings to the Hits of the search window, as soon as they change", async () => {
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string) => searchApi(url));
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "API tokens" }));
    await fireEvent.input(await screen.findByLabelText("Published path"), { target: { value: "/pics" } });
    await fireEvent.input(screen.getByLabelText("Target on this machine"), { target: { value: "/mnt/pics" } });
    await fireEvent.click(screen.getByRole("button", { name: "Add rule" }));
    await waitFor(() => expect(screen.getAllByRole("button", { name: "Remove" })).toHaveLength(1));
    await fireEvent.click(screen.getByRole("button", { name: /Back/ }));
    const copied: string[] = [];
    await copyPathOfBeach(copied);
    await waitFor(() => expect(copied).toEqual(["/mnt/pics/Beach.jpg"]));
  });

  it("starts with the Remap rules stored by an earlier visit", async () => {
    const server = location.origin;
    localStorage.setItem(`locate64:/:remap:${server}`, JSON.stringify([{ from: "/pics", to: "/home/me/pics" }]));
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string) => searchApi(url));
    const { default: App } = await import("../src/App.svelte");
    render(App);
    const copied: string[] = [];
    await copyPathOfBeach(copied);
    await waitFor(() => expect(copied).toEqual(["/home/me/pics/Beach.jpg"]));
  });

  it("gives Follow the browser back: no stored language, the page in the browser's language, and a later browser change is followed", async () => {
    localStorage.setItem("locate64:/:language", '"de"');
    const browser = vi.spyOn(navigator, "language", "get").mockReturnValue("en-US");
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string) => api(url));
    const { default: App } = await import("../src/App.svelte");
    const first = render(App);
    // the stored choice wins
    await fireEvent.click(await screen.findByRole("button", { name: /Konto|Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "API-Token" }));
    const picker = (await screen.findByLabelText("Sprache")) as HTMLSelectElement;
    expect(picker.value).toBe("de");
    await fireEvent.change(picker, { target: { value: "" } });
    await waitFor(() => expect(screen.getByRole("heading", { name: "Settings" })).toBeTruthy());
    expect(localStorage.getItem("locate64:/:language")).toBeNull();
    // going back to the search window must not pin the language again
    await fireEvent.click(screen.getByRole("button", { name: /Back/ }));
    await screen.findByRole("button", { name: /Account/ });
    expect(localStorage.getItem("locate64:/:language")).toBeNull();
    first.unmount();
    document.documentElement.lang = "";

    browser.mockReturnValue("de-DE");
    render(App);
    expect(await screen.findByRole("button", { name: /Konto/ })).toBeTruthy();
    expect(localStorage.getItem("locate64:/:language")).toBeNull();
  });

  it("stores a language picked in the header through Settings", async () => {
    vi.spyOn(navigator, "language", "get").mockReturnValue("en-US");
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string) => api(url));
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.change(await screen.findByLabelText("Language"), { target: { value: "de" } });
    await waitFor(() => expect(localStorage.getItem("locate64:/:language")).toBe('"de"'));
  });

  it("tells the search window the History limit set in Settings, which then keeps and stores that many Queries", async () => {
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string) => searchApi(url));
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "API tokens" }));
    const limit = await screen.findByLabelText("Entries to keep");
    await fireEvent.input(limit, { target: { value: "0" } });
    await fireEvent.keyDown(limit, { key: "Enter" });
    await fireEvent.click(screen.getByRole("button", { name: /Back/ }));
    await fireEvent.input(await screen.findByLabelText("Search files…"), { target: { value: "beach" } });
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }), { timeout: 3000 });
    await fireEvent.keyDown(screen.getByLabelText("Search files…"), { key: "Enter" });
    await new Promise((r) => setTimeout(r, 100));
    expect(JSON.parse(localStorage.getItem("locate64:/:history") ?? "[]")).toEqual([]);
  });
});
