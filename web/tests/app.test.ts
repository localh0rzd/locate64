import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { existsSync } from "node:fs";
import { LocalState } from "../src/lib/storage";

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

/** The ids of every message the page rendered, to count the notices it asked for. */
const notices: string[] = [];
vi.mock("../src/lib/messages", async (original) => {
  const actual: any = await original();
  return {
    ...actual,
    render: (language: string, message: { id: string }) => {
      notices.push(message.id);
      return actual.render(language, message);
    },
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

  describe("the header says who is signed in", () => {
    const bootAs = async (who: object) => {
      vi.stubGlobal("EventSource", FakeEventSource);
      vi.stubGlobal("fetch", async (url: string) =>
        url.endsWith("api/v1/user") ? new Response(JSON.stringify(who), { status: 200 }) : api(url),
      );
      const { default: App } = await import("../src/App.svelte");
      render(App);
      return await screen.findByRole("button", { name: /Account/ });
    };

    it("shows the User's name on the menu button, with Account as its accessible name", async () => {
      const button = await bootAs({ username: "a", is_admin: false });
      expect(button.textContent?.replace(/\s+/g, " ").trim()).toBe("a \u25BE");
      expect(button.querySelector(".user-name")?.textContent).toBe("a");
      expect(button.querySelector("[aria-hidden]")?.textContent).toBe("\u25BE");
      expect(button.getAttribute("aria-label")).toBe("Account: a");
    });

    it("shows the provider account beside the Admin of an admin-group sign-in", async () => {
      const button = await bootAs({ username: "admin", is_admin: true, oidc_account: "a" });
      expect(button.querySelector(".user-name")?.textContent).toBe("admin (a)");
      expect(button.getAttribute("aria-label")).toBe("Account: admin (a)");
    });

    it("shows the provider account as text only", async () => {
      const button = await bootAs({ username: "admin", is_admin: true, oidc_account: "<img src=x onerror=alert(1)>" });
      expect(button.textContent).toContain("admin (<img src=x onerror=alert(1)>)");
      expect(button.querySelector("img")).toBeNull();
    });

    it("keeps a long name to the header's row: cut with an ellipsis, never wrapped", () => {
      const css = readFileSync(join(process.cwd(), "src/app.css"), "utf8");
      const button = css.match(/\.user-menu > button\s*\{([^}]*)\}/)![1];
      expect(button).toMatch(/display:\s*inline-flex/);
      expect(button).toMatch(/max-width:/);
      const name = css.match(/\.user-menu > button \.user-name\s*\{([^}]*)\}/)![1];
      expect(name).toMatch(/min-width:\s*0/);
      expect(name).toMatch(/overflow:\s*hidden/);
      expect(name).toMatch(/text-overflow:\s*ellipsis/);
      expect(name).toMatch(/white-space:\s*nowrap/);
    });
  });

  /** The open Settings dialog (the search window stays in the page behind it, inert). */
  const dialog = () => within(screen.getByRole("dialog", { name: /Settings|Einstellungen/ }));
  const category = async (name: string) => {
    await fireEvent.click(within(await screen.findByRole("navigation", { name: /categories|Kategorien/ })).getByRole("button", { name }));
  };

  it("opens the Settings dialog from the User menu, at its own route, and goes back to the search window", async () => {
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string) => api(url));
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Account\u2026" }));
    expect(await screen.findByRole("heading", { name: "Settings" })).toBeTruthy();
    expect(location.pathname).toBe("/settings");
    expect(await screen.findByText("laptop")).toBeTruthy();
    await fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
    expect(await screen.findByRole("button", { name: /Account/ })).toBeTruthy();
    await waitFor(() => expect(location.pathname).toBe("/"));
  });

  describe("the Settings dialog over the search window", () => {
    const boot = async () => {
      vi.stubGlobal("EventSource", FakeEventSource);
      vi.stubGlobal("fetch", async (url: string) => api(url));
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await screen.findByRole("button", { name: "Tools" });
    };
    const query = () => document.querySelector<HTMLInputElement>("[data-query-field]")!;
    const closed = () => expect(screen.queryByRole("dialog", { name: "Settings" })).toBeNull();

    it("opens from Tools, closes on Escape, and gives focus back to Tools with the search window kept", async () => {
      await boot();
      await fireEvent.input(query(), { target: { value: "report" } });
      await fireEvent.click(screen.getByRole("button", { name: "Tools" }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Settings\u2026" }));
      const dialog = await screen.findByRole("dialog", { name: "Settings" });
      expect(dialog.contains(document.activeElement)).toBe(true);
      expect(query().value).toBe("report");
      await fireEvent.keyDown(document.activeElement!, { key: "Escape" });
      await waitFor(closed);
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Tools" }));
      expect(query().value).toBe("report");
      await waitFor(() => expect(location.pathname).toBe("/"));
    });

    it("has only the menus that offer something: View and Tools", async () => {
      await boot();
      const bar = within(screen.getByRole("navigation", { name: "Menu" }));
      expect(bar.getAllByRole("button").map((b) => b.textContent)).toEqual(["View", "Tools"]);
    });

    it("offers a signed-in User no Sign in in the menu bar", async () => {
      await boot();
      expect(within(screen.getByRole("navigation", { name: "Menu" })).queryByRole("button", { name: "Sign in" })).toBeNull();
    });

    it("closes the Tools menu on Escape without clearing the Query", async () => {
      await boot();
      await fireEvent.input(query(), { target: { value: "report" } });
      const tools = screen.getByRole("button", { name: "Tools" });
      await fireEvent.click(tools);
      await fireEvent.keyDown(screen.getByRole("menuitem", { name: "Settings\u2026" }), { key: "Escape" });
      expect(screen.queryByRole("menuitem", { name: "Settings\u2026" })).toBeNull();
      expect(document.activeElement).toBe(tools);
      expect(query().value).toBe("report");
    });

    it("ends the toolbar with the preview toggle and the gear, as the desktop does", async () => {
      await boot();
      const buttons = [...document.querySelectorAll(".toolbar > button")].map((b) => b.getAttribute("aria-label"));
      expect(buttons.slice(-2)).toEqual(["Preview", "Settings"]);
      expect(within(screen.getByRole("navigation", { name: "Menu" })).queryByRole("button", { name: "Settings" })).toBeNull();
    });

    it("opens from the gear and returns focus to it", async () => {
      await boot();
      const gear = screen.getByRole("button", { name: "Settings" });
      gear.focus();
      await fireEvent.click(gear);
      await screen.findByRole("dialog", { name: "Settings" });
      await fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
      await waitFor(closed);
      expect(document.activeElement).toBe(gear);
    });

    it("opens on Ctrl+, from the Query field and does not type the comma", async () => {
      await boot();
      query().focus();
      await fireEvent.keyDown(query(), { key: ",", ctrlKey: true });
      await screen.findByRole("dialog", { name: "Settings" });
      expect(query().value).toBe("");
    });

    it("opens for the settings route over the search window, and a click on the backdrop closes it", async () => {
      history.replaceState({}, "", "/settings");
      await boot();
      await screen.findByRole("dialog", { name: "Settings" });
      expect(query()).toBeTruthy();
      await fireEvent.pointerDown(document.querySelector(".settings-backdrop")!);
      await fireEvent.click(document.querySelector(".settings-backdrop")!);
      await waitFor(closed);
      expect(query()).toBeTruthy();
    });

    it("goes back in the browser's history on close when this session opened Settings, so Back does not reopen it", async () => {
      await boot();
      const back = vi.spyOn(history, "back");
      const push = vi.spyOn(history, "pushState");
      await fireEvent.click(screen.getByRole("button", { name: "Settings" }));
      await screen.findByRole("dialog", { name: "Settings" });
      expect(location.pathname).toBe("/settings");
      push.mockClear();
      await fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
      await waitFor(closed);
      expect(back).toHaveBeenCalledTimes(1);
      expect(push).not.toHaveBeenCalled();
      await waitFor(() => expect(location.pathname).toBe("/"));
    });

    it("pushes the search window's address on close when Settings was entered by the route", async () => {
      history.replaceState({}, "", "/settings");
      await boot();
      await screen.findByRole("dialog", { name: "Settings" });
      const back = vi.spyOn(history, "back");
      const push = vi.spyOn(history, "pushState");
      await fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
      await waitFor(closed);
      expect(back).not.toHaveBeenCalled();
      expect(push).toHaveBeenCalledTimes(1);
    });

    it("opens on the first category when the browser's Forward enters Settings again", async () => {
      await boot();
      await fireEvent.click(screen.getByRole("button", { name: /Account/ }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Account\u2026" }));
      const nav = () => within(screen.getByRole("navigation", { name: "Settings categories" }));
      await screen.findByRole("dialog", { name: "Settings" });
      expect(nav().getByRole("button", { name: "Account" }).getAttribute("aria-current")).toBe("true");
      await fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
      await waitFor(closed);
      await waitFor(() => expect(location.pathname).toBe("/"));
      history.forward();
      await screen.findByRole("dialog", { name: "Settings" });
      expect(nav().getByRole("button", { name: "General" }).getAttribute("aria-current")).toBe("true");
    });

    it("moves through the Tools menu with the arrow keys, starting on its first item", async () => {
      await boot();
      await fireEvent.click(screen.getByRole("button", { name: "Tools" }));
      await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Settings\u2026" })));
      await fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
      expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Settings\u2026" }));
      await fireEvent.keyDown(document.activeElement!, { key: "Escape" });
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Tools" }));
    });

    it("does not send the keys typed in the dialog to the search window", async () => {
      await boot();
      await fireEvent.click(screen.getByRole("button", { name: "Settings" }));
      const dialog = await screen.findByRole("dialog", { name: "Settings" });
      await fireEvent.keyDown(document.querySelector<HTMLElement>(".settings-bar button")!, { key: "a" });
      expect(query().value).toBe("");
    });

    it("shows the Server administration once the Server says the User is its Admin, and takes it away with a note when they lose it", async () => {
      let isAdmin = false;
      vi.stubGlobal("EventSource", FakeEventSource);
      vi.stubGlobal("fetch", async (url: string) =>
        url.endsWith("api/v1/user") ? new Response(JSON.stringify({ username: "u", is_admin: isAdmin }), { status: 200 }) : api(url),
      );
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await screen.findByRole("button", { name: "Tools" });
      await fireEvent.click(screen.getByRole("button", { name: /Account/ }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Account\u2026" }));
      const nav = async () => within(await screen.findByRole("navigation", { name: "Settings categories" }));
      expect((await nav()).queryByRole("button", { name: "Server" })).toBeNull();
      // another tab made them the Admin: the page sees it when it is looked at again
      isAdmin = true;
      window.dispatchEvent(new Event("focus"));
      await waitFor(async () => expect((await nav()).getByRole("button", { name: "Server" })).toBeTruthy());
      await fireEvent.click((await nav()).getByRole("button", { name: "Server" }));
      isAdmin = false;
      window.dispatchEvent(new Event("focus"));
      await waitFor(async () => expect((await nav()).queryByRole("button", { name: "Server" })).toBeNull());
      expect(notices).toContain("admin-lost");
    });

    it("shows the Admin the Tunnel's state in Settings, Server, and follows the event stream without a reload", async () => {
      let tunnel = "connecting";
      vi.stubGlobal("EventSource", FakeEventSource);
      vi.stubGlobal("fetch", async (url: string) => {
        if (url.endsWith("api/v1/user")) return new Response(JSON.stringify({ username: "u", is_admin: true }), { status: 200 });
        if (url.endsWith("api/v1/admin/tunnel"))
          return new Response(JSON.stringify({ state: tunnel, error: null, retry_at: null, cloudflare_access: false }), { status: 200 });
        return api(url);
      });
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await screen.findByRole("button", { name: "Tools" });
      await fireEvent.click(screen.getByRole("button", { name: /Account/ }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Account\u2026" }));
      const nav = async () => within(await screen.findByRole("navigation", { name: "Settings categories" }));
      await waitFor(async () => expect((await nav()).getByRole("button", { name: "Server" })).toBeTruthy());
      await fireEvent.click((await nav()).getByRole("button", { name: "Server" }));
      const part = () => screen.getByRole("region", { name: "Tunnel" });
      await waitFor(() => expect(part().textContent).toContain("Connecting to Cloudflare"));
      tunnel = "connected";
      FakeEventSource.all.find((s) => !s.closed)!.listeners.get("config_changed")!({ data: JSON.stringify({ part: "tunnel" }) });
      await waitFor(() => expect(part().textContent).toContain("Connected. This Server"));
    });

    it("opens Account from the User menu on the Account category", async () => {
      await boot();
      await fireEvent.click(screen.getByRole("button", { name: /Account/ }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Account\u2026" }));
      const nav = within(await screen.findByRole("navigation", { name: "Settings categories" }));
      expect(nav.getByRole("button", { name: "Account" }).getAttribute("aria-current")).toBe("true");
    });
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
    await fireEvent.click(screen.getByRole("menuitem", { name: "Account\u2026" }));
    await category("General");
    await fireEvent.change(await dialog().findByLabelText("Language"), { target: { value: "de" } });
    await dialog().findByRole("heading", { name: "Einstellungen" });
    await fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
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
    await fireEvent.click(screen.getByRole("menuitem", { name: "Account\u2026" }));
    await category("Opening files");
    await fireEvent.input(await dialog().findByLabelText("Published path"), { target: { value: "/pics" } });
    await fireEvent.input(dialog().getByLabelText("Target on this machine"), { target: { value: "/mnt/pics" } });
    await fireEvent.click(dialog().getByRole("button", { name: "Add rule" }));
    await waitFor(() => expect(dialog().getAllByRole("button", { name: "Remove" })).toHaveLength(1));
    await fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
    const copied: string[] = [];
    await copyPathOfBeach(copied);
    await waitFor(() => expect(copied).toEqual(["/mnt/pics/Beach.jpg"]));
  });

  const folderHit = (name: string, folder: string) => ({
    database: "media", path: `/pics/${name}`, name, type: "file", flags: {}, size: 2048, mtime: 1_700_000_000,
    name_match_ranges: [[0, 4]], rank_class: "prefix", web_folder_link: folder,
  });
  const folderApi = (hits: unknown[]) => (url: string) =>
    url.endsWith("api/v1/search")
      ? new Response(JSON.stringify({ result_id: null, offset: 0, hits, total: hits.length, capped: false }), { status: 200 })
      : api(url);
  const rows = () => [...document.querySelectorAll<HTMLElement>(".scroller [role=option]")];
  async function searchFor(hits: unknown[]) {
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string) => folderApi(hits)(url));
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.input(await screen.findByLabelText("Search files…"), { target: { value: "pic" } });
    await waitFor(() => expect(rows().length).toBe(hits.length), { timeout: 3000 });
  }

  it("copies one Web folder link line for two Hits in the same folder, and opens a Web folder link, from the row menu", async () => {
    const copied: string[] = [];
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (t: string) => void copied.push(t) } });
    const opened = vi.spyOn(window, "open").mockReturnValue(null);
    await searchFor([folderHit("pic1.jpg", "https://files.example/pics/"), folderHit("pic2.jpg", "https://files.example/pics/")]);
    await fireEvent.click(rows()[0]!);
    await fireEvent.click(rows()[1]!, { ctrlKey: true });
    await fireEvent.contextMenu(rows()[1]!);
    const menu = within(await screen.findByRole("menu"));
    expect(menu.queryByRole("menuitem", { name: "Open web folder in browser" })).toBeNull(); // Open is for one Hit
    await fireEvent.click(menu.getByRole("menuitem", { name: "Copy web folder link" }));
    await waitFor(() => expect(copied).toEqual(["https://files.example/pics/"]));
    // one Hit: Open web folder in browser
    await fireEvent.click(rows()[0]!);
    await fireEvent.contextMenu(rows()[0]!);
    await fireEvent.click(await screen.findByRole("menuitem", { name: "Open web folder in browser" }));
    expect(opened.mock.calls).toEqual([["https://files.example/pics/", "_blank", "noopener"]]);
  });

  describe("an open menu keeps the keys from the hit list", () => {
    const button = (selector: string) => () => document.querySelector<HTMLElement>(selector)!;
    const menus: [string, () => HTMLElement][] = [
      ["View", () => screen.getByRole("button", { name: "View" })],
      ["Tools", () => screen.getByRole("button", { name: "Tools" })],
      ["User", button(".user-menu > button")],
      ["filter", button(".chip.add")],
      ["columns", button(".header-tools > button")],
      ["save search", button(".star")],
    ];
    const focusedRow = () => rows().findIndex((r) => r.classList.contains("focused"));
    const hits = ["pic1.jpg", "pic2.jpg", "pic3.jpg"].map((n) => folderHit(n, "https://files.example/pics/"));
    const press = (key: string) => fireEvent.keyDown(document.activeElement!, { key });

    it.each(menus)("%s menu", async (_name, trigger) => {
      await searchFor(hits);
      rows()[1]!.focus();
      await fireEvent.click(rows()[1]!);
      expect(focusedRow()).toBe(1);
      // a real click focuses the button first
      trigger().focus();
      await fireEvent.click(trigger());
      const menu = screen.getByRole("menu");
      await new Promise((r) => setTimeout(r, 20));
      for (const key of ["ArrowDown", "ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight", "End", "Home", "PageDown", "PageUp", "x"]) {
        await press(key);
        expect([key, focusedRow()]).toEqual([key, 1]);
        expect([key, menu.isConnected && menu.contains(document.activeElement)]).toEqual([key, true]);
      }
      expect(document.querySelector<HTMLInputElement>("[data-query-field]")!.value).toBe("pic");
      await press("Escape");
      expect(screen.queryByRole("menu")).toBeNull();
      expect(document.activeElement).toBe(trigger());
      expect(document.querySelector<HTMLInputElement>("[data-query-field]")!.value).toBe("pic");
    });

    it("context menu", async () => {
      await searchFor(hits);
      await fireEvent.click(rows()[1]!);
      await fireEvent.contextMenu(rows()[1]!);
      const menu = await screen.findByRole("menu");
      await new Promise((r) => setTimeout(r, 20));
      for (const key of ["ArrowDown", "ArrowUp", "End", "Home"]) {
        await press(key);
        expect([key, focusedRow()]).toEqual([key, 1]);
        expect([key, menu.isConnected && menu.contains(document.activeElement)]).toEqual([key, true]);
      }
      await press("Escape");
      expect(screen.queryByRole("menu")).toBeNull();
      expect(document.querySelector<HTMLInputElement>("[data-query-field]")!.value).toBe("pic");
    });
  });

  it("leaves Ctrl+Shift+K to the browser with nothing selected, and claims it for a selected Hit with a Web folder link", async () => {
    await searchFor([folderHit("pic1.jpg", "https://files.example/pics/")]);
    const ctrlShiftK = { key: "K", ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true };
    // fireEvent returns false when preventDefault was called
    expect(await fireEvent.keyDown(document.body, ctrlShiftK)).toBe(true);
    await fireEvent.click(rows()[0]!);
    expect(await fireEvent.keyDown(rows()[0]!, ctrlShiftK)).toBe(false);
  });

  it("says Couldn't copy when neither navigator.clipboard nor execCommand can copy", async () => {
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.stubGlobal("fetch", async (url: string) => searchApi(url));
    (document as any).execCommand = () => false;
    try {
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await fireEvent.input(await screen.findByLabelText("Search files…"), { target: { value: "beach" } });
      await waitFor(() => screen.getByText("Beach.jpg", { exact: false }), { timeout: 3000 });
      await fireEvent.click(document.querySelector<HTMLElement>(".scroller [role=option]")!);
      await fireEvent.click(screen.getByRole("button", { name: "Copy path" }));
      await waitFor(() => expect(screen.getByText("Couldn't copy").getAttribute("role")).toBe("status"));
    } finally {
      delete (document as any).execCommand;
    }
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
    await fireEvent.click(screen.getByRole("menuitem", { name: "Konto\u2026" }));
    await category("Allgemein");
    const picker = (await dialog().findByLabelText("Sprache")) as HTMLSelectElement;
    expect(picker.value).toBe("de");
    await fireEvent.change(picker, { target: { value: "" } });
    await waitFor(() => expect(screen.getByRole("heading", { name: "Settings" })).toBeTruthy());
    expect(localStorage.getItem("locate64:/:language")).toBeNull();
    // going back to the search window must not pin the language again
    await fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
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
    await fireEvent.click(screen.getByRole("menuitem", { name: "Account\u2026" }));
    await category("General");
    const limit = await dialog().findByLabelText("Entries to keep");
    await fireEvent.input(limit, { target: { value: "0" } });
    await fireEvent.keyDown(limit, { key: "Enter" });
    await fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
    await fireEvent.input(await screen.findByLabelText("Search files…"), { target: { value: "beach" } });
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }), { timeout: 3000 });
    await fireEvent.keyDown(screen.getByLabelText("Search files…"), { key: "Enter" });
    await new Promise((r) => setTimeout(r, 100));
    expect(JSON.parse(localStorage.getItem("locate64:/:history") ?? "[]")).toEqual([]);
  });

  it("opens Settings at the Web links with an own row for the folder 'Add a web link for me…' was used on", async () => {
    vi.stubGlobal("EventSource", FakeEventSource);
    const folder = { database: "media", path: "/media/pics", name: "pics", type: "dir", flags: {}, size: null, mtime: 1_700_000_000, name_match_ranges: [], rank_class: "exact" };
    vi.stubGlobal("fetch", async (url: string) => {
      if (url.endsWith("api/v1/search")) return new Response(JSON.stringify({ result_id: null, offset: 0, hits: [folder], total: 1, capped: false }), { status: 200 });
      if (url.endsWith("api/v1/web-links")) return new Response(JSON.stringify({ admin: [], own: [] }), { status: 200 });
      return api(url);
    });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await fireEvent.input(await screen.findByLabelText("Search files…"), { target: { value: "pics" } });
    const row = await waitFor(() => {
      const r = document.querySelector<HTMLElement>(".scroller [role=option]");
      if (!r) throw new Error("no row yet");
      return r;
    });
    await fireEvent.contextMenu(row);
    await fireEvent.click(await screen.findByRole("menuitem", { name: "Add a web link for me…" }));
    const settings = within(await screen.findByRole("dialog", { name: "Settings" }));
    const own = await waitFor(() => settings.getByRole("group", { name: "Your own links, which win over the Admin's" }));
    expect((within(own).getByLabelText("Path prefix") as HTMLInputElement).value).toBe("/media/pics");
    expect(document.activeElement).toBe(within(own).getByLabelText("Web address"));
  });

  describe("Tools and the screen's size", () => {
    const serve = (admin: boolean, requested: string[] = []) => {
      vi.stubGlobal("EventSource", FakeEventSource);
      vi.stubGlobal("fetch", async (url: string) => {
        const path = new URL(url).pathname + new URL(url).search;
        requested.push(path);
        if (path.endsWith("api/v1/user")) return new Response(JSON.stringify({ username: "u", is_admin: admin }), { status: 200 });
        if (path.endsWith("api/v1/databases")) return new Response(JSON.stringify([{ name: "media" }]), { status: 200 });
        if (path.includes("api/v1/admin/browse")) {
          return new Response(JSON.stringify({ path: "/", parent: null, entries: [{ name: "srv", is_dir: true, symlink: false, hidden: false }], truncated: false }), { status: 200 });
        }
        return new Response("[]", { status: 200 });
      });
    };
    const screenOf = (widthQueries: string[]) =>
      vi.stubGlobal("matchMedia", (query: string) => ({
        matches: widthQueries.includes(query),
        media: query,
        addEventListener() {},
        removeEventListener() {},
      }));

    it("opens the add-folder wizard from Tools ▸ Add a folder… for the Admin, over Indexed folders", async () => {
      const requested: string[] = [];
      serve(true, requested);
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await fireEvent.click(await screen.findByRole("button", { name: "Tools" }));
      await fireEvent.click(await screen.findByRole("menuitem", { name: "Add a folder…" }));
      const wizard = await screen.findByRole("dialog", { name: "Add a folder" });
      expect(await within(wizard).findByRole("button", { name: "srv" })).toBeTruthy();
      expect(requested.some((p) => p.includes("api/v1/admin/browse?path="))).toBe(true);
      expect(location.pathname).toBe("/settings");
    });

    it("does not offer Add a folder… to a User who is not the Admin", async () => {
      serve(false);
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await fireEvent.click(await screen.findByRole("button", { name: "Tools" }));
      expect(screen.queryByRole("menuitem", { name: "Add a folder…" })).toBeNull();
    });

    it("starts with the sidebar closed below 1024px, and open on a wider screen", async () => {
      serve(false);
      screenOf(["(max-width: 1023.98px)"]);
      // the stored preference is an open Preview
      const stored = { view: "details", optional_columns: [], sort: "ranked", preview_open: true, preview_width: 360, thumbnail_size: 128 };
      const store = new LocalState(localStorage, "/");
      store.saveViewSettings("media", stored as never);
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await screen.findByRole("button", { name: "Tools" });
      await waitFor(() => expect(document.querySelector(".sidebar")).toBeNull());
      expect(screen.getByRole("button", { name: "Sources" }).getAttribute("aria-pressed")).toBe("false");
      expect(document.querySelector(".preview")).toBeNull();
      expect(screen.getByRole("button", { name: "Preview" }).getAttribute("aria-pressed")).toBe("false");
      // and the closed start was not stored
      expect(store.viewSettings("media")).toMatchObject({ preview_open: true });
      cleanup();
      localStorage.clear();
      screenOf([]);
      render(App);
      await screen.findByRole("button", { name: "Tools" });
      await waitFor(() => expect(document.querySelector(".sidebar")).not.toBeNull());
    });

    it("drops the view-mode segments below 560px and keeps the modes in the View menu", async () => {
      serve(false);
      screenOf(["(max-width: 559.98px)"]);
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await fireEvent.click(await screen.findByRole("button", { name: "View" }));
      expect(document.querySelector(".segmented")).toBeNull();
      const modes = screen.getAllByRole("menuitemradio");
      expect(modes.map((m) => m.textContent)).toEqual(["Details", "List", "Thumbnails"]);
      await fireEvent.click(modes[1]!);
      await fireEvent.click(screen.getByRole("button", { name: "View" }));
      expect(screen.getByRole("menuitemradio", { name: "List" }).getAttribute("aria-checked")).toBe("true");
    });

    it("keeps the segments at 560px and wider", async () => {
      serve(false);
      screenOf([]);
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await screen.findByRole("button", { name: "Tools" });
      expect([...document.querySelectorAll(".segmented button")].map((b) => b.textContent)).toEqual(["Details", "List", "Thumbnails"]);
    });
  });

  describe("Update control", () => {
    const nowSecs = () => Math.floor(Date.now() / 1000);
    const DOCS = {
      name: "docs",
      transform: null,
      one_filesystem: true,
      schedule: "daily",
      roots: [{ scan_path: "/srv/docs", published_path: "/srv/docs", exclude: [], global_exclude: false }],
      managed_by: null,
      schedule_managed_by: null,
      remap_suggestions: [],
    };

    interface Call {
      method: string;
      path: string;
      csrf: string | undefined;
    }

    /** Starts the app as an Admin or as another User of a Server with one Database, `media`. */
    async function start(admin: boolean, answer: (call: Call) => Response | undefined = () => undefined) {
      const calls: Call[] = [];
      vi.stubGlobal("EventSource", FakeEventSource);
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        const call: Call = {
          method: init?.method ?? "GET",
          path: new URL(url).pathname,
          csrf: (init?.headers as Record<string, string> | undefined)?.["x-locate64-csrf"],
        };
        calls.push(call);
        const own = answer(call);
        if (own) return own;
        if (call.path.endsWith("api/v1/user")) return new Response(JSON.stringify({ username: "u", is_admin: admin }), { status: 200 });
        if (call.path.endsWith("api/v1/databases")) {
          const idle = (name: string) => ({ name, update_state: "idle", last_updated: 1_700_000_000, entries: 1000 });
          return new Response(JSON.stringify([idle("media"), idle("docs")]), { status: 200 });
        }
        if (call.path.endsWith("api/v1/admin/settings/guest-access")) return new Response(JSON.stringify({ enabled: false, locked: false }), { status: 200 });
        if (call.path.endsWith("api/v1/admin/exclude")) return new Response(JSON.stringify({ patterns: [], managed_by: null }), { status: 200 });
        if (call.path.endsWith("api/v1/admin/databases") && call.method === "GET") return new Response(JSON.stringify([DOCS, { ...DOCS, name: "media" }]), { status: 200 });
        if (call.path.includes("api/v1/admin/databases/")) return new Response(JSON.stringify({ state: "queued" }), { status: 202 });
        return new Response("[]", { status: 200 });
      });
      const { default: App } = await import("../src/App.svelte");
      render(App);
      await screen.findByRole("button", { name: /Account/ });
      const stream = FakeEventSource.all.find((e) => !e.closed)!;
      const emit = (name: string, data: unknown) => stream.listeners.get(name)!({ data: JSON.stringify(data) });
      return { calls, emit };
    }

    const detail = (database: string, over: Record<string, unknown> = {}) => ({
      database,
      phase: "scanning",
      files: 400,
      folders: 20,
      bytes: 5000,
      errors: 2,
      recent_dir: "/srv/media/new",
      started: nowSecs() - 10,
      previous_entries: 1000,
      ...over,
    });

    const rowOf = (name: string) => within(document.querySelector<HTMLElement>(".sidebar")!).getByText(name).closest("li") as HTMLElement;
    const menuOf = (name: string) => within(rowOf(name)).getByRole("button", { name: `More for ${name}` });

    it("lays a Database row out in two lines: checkbox, name and the menu, then the rest; the full name is a tooltip", async () => {
      const { emit } = await start(true);
      emit("update_detail", detail("media"));
      const menu = await within(rowOf("media")).findByRole("button", { name: "More for media" });
      const row = rowOf("media");
      const main = row.querySelector(".source-main")!;
      const sub = row.querySelector(".source-sub")!;
      expect(main.querySelector("input[type=checkbox]")).not.toBeNull();
      expect(main.querySelector(".source-name")!.getAttribute("title")).toBe("media");
      expect(main.contains(menu)).toBe(true);
      expect(sub.contains(menu)).toBe(false);
      expect(sub.textContent).toContain("42%");
      // the Search-locally label leads the second line; "synced ..." and the rest follow it
      const kids = [...sub.children];
      const locally = kids.findIndex((k) => k.classList.contains("search-locally"));
      const synced = kids.findIndex((k) => k.classList.contains("last-synced"));
      if (locally >= 0) expect(locally).toBe(0);
      if (synced >= 0) expect(synced).toBeGreaterThan(locally);
      // the main line comes first in the document, for the keyboard and screen readers
      expect(main.compareDocumentPosition(sub) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    });

    it("lets the Admin start an Update from the row menu and shows the compact line the SSE events feed", async () => {
      const { calls, emit } = await start(true);
      await fireEvent.click(menuOf("media"));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Update now" }));
      await waitFor(() => expect(calls.find((c) => c.method === "POST")).toBeTruthy());
      expect(calls.find((c) => c.method === "POST")).toMatchObject({ path: "/api/v1/admin/databases/media/update", csrf: "1" });
      expect(within(rowOf("media")).getByText("Update queued")).toBeTruthy();
      emit("update_detail", detail("media"));
      await waitFor(() => expect(within(rowOf("media")).getByText("42% (420 Entries)")).toBeTruthy());
    });

    it("treats a start the Server refuses as a failed Update: the row is idle again and the User is told", async () => {
      const { calls } = await start(true, (c) => (c.method === "POST" ? new Response(JSON.stringify({ error: "update_already_running" }), { status: 409 }) : undefined));
      await fireEvent.click(menuOf("media"));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Update now" }));
      await waitFor(() => expect(calls.some((c) => c.method === "POST")).toBe(true));
      expect((await screen.findByRole("alert")).textContent).toContain("Update of media failed");
      expect(within(rowOf("media")).queryByText("Update queued")).toBeNull();
    });

    it("says nothing when a Stop fails", async () => {
      const { calls, emit } = await start(true, (c) => (c.method === "DELETE" ? new Response("{}", { status: 409 }) : undefined));
      emit("update_detail", detail("media"));
      await fireEvent.click(await within(rowOf("media")).findByRole("button", { name: "More for media" }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Stop" }));
      await waitFor(() => expect(calls.some((c) => c.method === "DELETE")).toBe(true));
      await new Promise((r) => setTimeout(r, 20));
      expect(screen.queryByRole("alert")).toBeNull();
    });

    it("moves the focus into the row menu, between its items, and Escape closes it without the page seeing the key", async () => {
      const { emit } = await start(true);
      emit("update_detail", detail("media"));
      const button = await within(rowOf("media")).findByRole("button", { name: "More for media" });
      await fireEvent.click(button);
      await waitFor(() => expect(document.activeElement?.getAttribute("role")).toBe("menuitem"));
      const first = document.activeElement as HTMLElement;
      const seen = vi.fn();
      window.addEventListener("keydown", seen);
      await fireEvent.keyDown(first, { key: "ArrowDown" });
      // a running Update offers only Stop: the arrows keep the focus on it, and the page does not see them
      expect(document.activeElement).toBe(first);
      await fireEvent.keyDown(first, { key: "ArrowUp" });
      expect(document.activeElement).toBe(first);
      await fireEvent.keyDown(first, { key: "Escape" });
      window.removeEventListener("keydown", seen);
      expect(seen).not.toHaveBeenCalled();
      expect(screen.queryByRole("menu")).toBeNull();
      expect(document.activeElement).toBe(button);
    });

    it("opens the Stop confirmation on Keep running, and Escape keeps the Update running", async () => {
      const { calls, emit } = await start(true);
      emit("update_detail", detail("media", { started: nowSecs() - 120 }));
      await fireEvent.click(await within(rowOf("media")).findByRole("button", { name: "More for media" }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Stop" }));
      const dialog = await screen.findByRole("alertdialog", { name: "Stop the Update of media" });
      await waitFor(() => expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Keep running" })));
      expect(dialog.getAttribute("aria-describedby")).toBeTruthy();
      expect(document.getElementById(dialog.getAttribute("aria-describedby")!)!.textContent).toContain("previous Index is kept");
      await fireEvent.keyDown(document.activeElement!, { key: "Escape" });
      expect(screen.queryByRole("alertdialog")).toBeNull();
      expect(calls.some((c) => c.method === "DELETE")).toBe(false);
    });

    it("does not bring back a confirmation left open when its Update ended, for a later Update past a minute", async () => {
      const { emit } = await start(true);
      emit("update_detail", detail("media", { started: nowSecs() - 120 }));
      await fireEvent.click(await within(rowOf("media")).findByRole("button", { name: "More for media" }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Stop" }));
      await screen.findByRole("alertdialog");
      emit("update_finished", { database: "media" });
      await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
      emit("update_detail", detail("media", { started: nowSecs() - 200 }));
      await waitFor(() => expect(within(rowOf("media")).getByText("42% (420 Entries)")).toBeTruthy());
      expect(screen.queryByRole("alertdialog")).toBeNull();
    });

    it("stops a young Update at once and asks first after a minute, in the page", async () => {
      const { calls, emit } = await start(true);
      emit("update_detail", detail("media"));
      await fireEvent.click(await within(rowOf("media")).findByRole("button", { name: "More for media" }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Stop" }));
      await waitFor(() => expect(calls.some((c) => c.method === "DELETE")).toBe(true));
      expect(screen.queryByRole("alertdialog")).toBeNull();
      expect(calls.find((c) => c.method === "DELETE")).toMatchObject({ path: "/api/v1/admin/databases/media/update", csrf: "1" });
    });

    it("asks before stopping an Update that ran over a minute", async () => {
      const { calls, emit } = await start(true);
      emit("update_detail", detail("media", { started: nowSecs() - 120 }));
      await fireEvent.click(await within(rowOf("media")).findByRole("button", { name: "More for media" }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Stop" }));
      const dialog = await screen.findByRole("alertdialog", { name: "Stop the Update of media" });
      expect(calls.some((c) => c.method === "DELETE")).toBe(false);
      await fireEvent.click(within(dialog).getByRole("button", { name: "Keep running" }));
      expect(screen.queryByRole("alertdialog")).toBeNull();
      await fireEvent.click(within(rowOf("media")).getByRole("button", { name: "More for media" }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Stop" }));
      await fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Stop" }));
      await waitFor(() => expect(calls.some((c) => c.method === "DELETE")).toBe(true));
      expect(within(rowOf("media")).getByText("Stopping…")).toBeTruthy();
    });

    it("shows a User who is not the Admin the phase and no controls", async () => {
      const { emit } = await start(false);
      expect(within(rowOf("media")).queryByRole("button", { name: /More for/ })).toBeNull();
      emit("update_progress", { database: "media", phase: "building" });
      await waitFor(() => expect(within(rowOf("media")).getByText("Building…")).toBeTruthy());
      expect(within(rowOf("media")).queryByRole("button")).toBeNull();
    });

    it("tells in the page that an Update failed, once, wherever the User is", async () => {
      const { emit } = await start(false);
      emit("update_progress", { database: "media", phase: "scanning" });
      emit("update_failed", { database: "media" });
      const alert = await screen.findByRole("alert");
      expect(alert.textContent).toContain("Update of media failed");
      expect(screen.getAllByRole("alert")).toHaveLength(1);
    });

    it("asks for one notice when both models see the same Update end", async () => {
      const { emit } = await start(true);
      // Settings knows `media` too (its page is open): both models notify for this one event
      await fireEvent.click(screen.getByRole("button", { name: /Account/ }));
      await fireEvent.click(screen.getAllByRole("menuitem")[0]!);
      await screen.findByRole("heading", { name: "Settings" });
      await category("Indexed folders");
      await within(await screen.findByRole("list", { name: "Databases" })).findByText("media");
      notices.length = 0;
      emit("update_failed", { database: "media" });
      await screen.findByRole("alert");
      expect(notices.filter((id) => id === "update-notify-failed")).toHaveLength(1);
      // the next end of the same Update is a new one
      emit("update_failed", { database: "media" });
      await waitFor(() => expect(notices.filter((id) => id === "update-notify-failed")).toHaveLength(2));
    });

    it("tells every refused start, also two in a row", async () => {
      const { calls } = await start(true, (c) => (c.method === "POST" ? new Response("{}", { status: 500 }) : undefined));
      notices.length = 0;
      for (const n of [1, 2]) {
        await fireEvent.click(await within(rowOf("media")).findByRole("button", { name: "More for media" }));
        await fireEvent.click(screen.getByRole("menuitem", { name: "Update now" }));
        await waitFor(() => expect(notices.filter((id) => id === "update-notify-failed")).toHaveLength(n));
      }
      expect(calls.filter((c) => c.method === "POST")).toHaveLength(2);
    });

    it("leaves Escape to the page while the row menu is closed", async () => {
      const { emit } = await start(true);
      emit("update_detail", detail("media"));
      const button = await within(rowOf("media")).findByRole("button", { name: "More for media" });
      const seen = vi.fn();
      window.addEventListener("keydown", seen);
      await fireEvent.keyDown(button, { key: "Escape" });
      await fireEvent.keyDown(button, { key: "ArrowDown" });
      window.removeEventListener("keydown", seen);
      expect(seen).toHaveBeenCalledTimes(2);
    });

    it("tells about a hand-started Update that took over 30 s, and stays silent for a short one", async () => {
      const { emit } = await start(true);
      await fireEvent.click(menuOf("media"));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Update now" }));
      emit("update_detail", detail("media", { started: nowSecs() - 5 }));
      emit("update_finished", { database: "media" });
      await new Promise((r) => setTimeout(r, 20));
      expect(screen.queryByRole("alert")).toBeNull();
      await fireEvent.click(await within(rowOf("media")).findByRole("button", { name: "More for media" }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Update now" }));
      emit("update_detail", detail("media", { started: nowSecs() - 40 }));
      emit("update_finished", { database: "media" });
      expect((await screen.findByRole("alert")).textContent).toContain("Update of media finished");
    });

    it("shows the Admin the detailed progress in Server administration from the same events", async () => {
      const { emit } = await start(true);
      await fireEvent.click(screen.getByRole("button", { name: /Account/ }));
      const items = screen.getAllByRole("menuitem");
      await fireEvent.click(items[0]!);
      await screen.findByRole("heading", { name: "Settings" });
      await category("Indexed folders");
      const databases = await screen.findByRole("list", { name: "Databases" });
      emit("update_detail", detail("docs"));
      await waitFor(() => expect(within(databases).getByText("Recently scanned")).toBeTruthy());
      const block = within(databases).getByText("Recently scanned").closest("dl") as HTMLElement;
      expect(block.textContent).toContain("/srv/media/new");
      expect(block.textContent).toContain("Files");
      expect(block.textContent).toContain("400");
      expect(block.textContent).toContain("≈42 %");
      emit("update_failed", { database: "docs" });
      expect((await screen.findByRole("alert")).textContent).toContain("Update of docs failed");
    });
  });
});

describe("the sign-in screen after signing out", () => {
  it("shows the sign-out notice on the setup page too", async () => {
    const { default: Setup } = await import("../src/components/Setup.svelte");
    render(Setup, { onsubmit: async () => {}, onsignin: () => {}, failure: null, notice: "Local data could not be deleted" });
    expect((await screen.findByText(/could not be deleted/)).getAttribute("role")).toBe("status");
  });

  it("tells what went wrong while signing out, such as local data that could not be deleted", async () => {
    const SignIn = (await import("../src/components/SignIn.svelte")).default;
    render(SignIn, { onsubmit: () => {}, failure: null, notice: "Local data could not be deleted" });
    expect((await screen.findByRole("status")).textContent).toContain("could not be deleted");
    cleanup();
    render(SignIn, { onsubmit: () => {}, failure: null });
    expect(screen.queryByRole("status")).toBeNull();
  });
});
