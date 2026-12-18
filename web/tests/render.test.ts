import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { tick } from "svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import Search from "../src/components/Search.svelte";
import { Host } from "../src/lib/host";
import { setLanguage } from "../src/lib/i18n.svelte";
import { buildPlatform } from "../src/lib/platform";
import { LocalState } from "../src/lib/storage";
import type { Model, ViewState } from "../src/lib/types";

// These tests run the real model: they need `npm run wasm` (scripts/build-wasm.sh).
const wasmFile = join(process.cwd(), "src/lib/wasm/locate64_wasm_bg.wasm");
const built = existsSync(wasmFile);

const BASE = "https://h.example/";
const HIT = {
  database: "media",
  path: "/pics/Beach.jpg",
  name: "Beach.jpg",
  type: "file",
  flags: {},
  size: 2048,
  mtime: 1_700_000_000,
  name_match_ranges: [[0, 5]],
  rank_class: "prefix",
};

async function open(contentPermission = true, phone = false, hits: object[] = [HIT], written: string[] = [], viewer: "user" | "guest" = "user", previewStatus = 200) {
  const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
  wasm.initSync({ module: readFileSync(wasmFile) });
  const platform = buildPlatform({ navigator: { language: "en-US" }, timeZone: "Europe/Berlin", serverName: "Home", contentPermission, phone, viewer });
  const model: Model = new wasm.SearchWindowModel(
    JSON.stringify([{ id: "media", server: "https://h.example", display_name: "Media" }]),
    JSON.stringify(platform),
  );
  let alive = true;
  let rerender: ((props: any) => Promise<void>) | undefined;
  const store = new Map<string, string>();
  const requests: { url: string; body?: any }[] = [];
  const timers: (() => void)[] = [];
  const state = new LocalState({ getItem: (k) => store.get(k) ?? null, setItem: (k, v) => void store.set(k, v), removeItem: (k) => void store.delete(k) }, "/");
  const host: Host = new Host(model, {
    fetch: (async (url: string, init?: RequestInit) => {
      requests.push({ url, body: init?.body ? JSON.parse(init.body as string) : undefined });
      if (url.includes("/preview")) {
        if (previewStatus !== 200) return new Response(JSON.stringify({ code: "no_content_permission" }), { status: previewStatus });
        // a picture or a video: the Server's preview descriptor points at the content
        const media = /\.(png|mp4)$/.exec(new URL(url).searchParams.get("path") ?? "");
        if (media) return new Response(JSON.stringify({ kind: media[1] === "png" ? "image" : "video", content_url: url.replace("/preview", "/content") }), { status: 200 });
        return new Response(JSON.stringify({ kind: "text", text: "hello preview" }), { status: 200 });
      }
      if (url.endsWith("api/v1/search")) {
        return new Response(JSON.stringify({ result_id: null, offset: 0, hits, total: hits.length, capped: false }), { status: 200 });
      }
      return new Response("[]", { status: 200 });
    }) as unknown as typeof fetch,
    base: BASE,
    objectUrls: { createObjectURL: () => "blob:thumbnail", revokeObjectURL: () => {} },
    state,
    clipboard: { copy: async (text: string) => (written.push(text), true) },
    download: () => {},
    setTimeout: (fn) => (timers.push(fn), timers.length),
    clearTimeout: () => {},
    now: () => 1_700_000_000,
    // Not inside the effect that sent the event: the page applies props between effect runs.
    onView: (v) => queueMicrotask(() => alive && void rerender?.({ view: v })),
    onNotice: () => {},
    onLanguage: setLanguage,
    onSignedOut: () => {},
    navigate: () => {},
  });
  host.start({ admin: false, guest: viewer === "guest" });
  const result = render(Search, { view: host.view(), host, base: BASE, notice: null, ondismiss: () => {}, local: state });
  rerender = result.rerender as any;
  open_.push(host);
  stops.push(() => (alive = false));
  const runTimers = async () => {
    while (timers.length) timers.shift()!();
    await new Promise((r) => setTimeout(r, 0));
  };
  return { host, requests, runTimers, store, notice: (text: string | null) => rerender!({ view: host.view(), notice: text }) };
}

// Hosts opened by a test: closed before the components go, so no late
// answer touches a torn-down page.
const open_: Host[] = [];
const stops: (() => void)[] = [];

afterEach(async () => {
  for (const stop of stops.splice(0)) stop();
  for (const host of open_.splice(0)) host.close();
  // Let the last prop update reach the components before they are torn down.
  await tick();
  cleanup();
  await tick();
  await new Promise((r) => setTimeout(r, 0));
  setLanguage("en");
});

describe.skipIf(!built)("the search window renders the model's view", () => {
  it("shows the web header: Server name, User menu and language picker", async () => {
    await open();
    expect(screen.getByText("Home")).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: /Account/ }));
    expect(screen.getAllByRole("menuitem").map((e) => e.textContent)).toEqual(["Account\u2026", "Saved searches", "Sign out"]);
    const language = screen.getByLabelText("Language") as HTMLSelectElement;
    expect([...language.options].map((o) => o.value)).toEqual(["en", "de"]);
  });

  it("shows the Start panel with the cheat sheet while the Query is empty, and no search-locally toggle", async () => {
    await open();
    expect(screen.getByText("Search syntax")).toBeTruthy();
    expect(screen.getByText("size:>1M")).toBeTruthy();
    expect(screen.queryByText(/search locally/i)).toBeNull();
  });

  it("searches the Server with the browser's time zone and renders the Hit with its match highlighted", async () => {
    const { requests, runTimers } = await open();
    await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
    await runTimers();
    await waitFor(() => expect(screen.getByText("Beach.jpg", { exact: false })).toBeTruthy());
    const search = requests.find((r) => r.url.endsWith("api/v1/search"))!;
    expect(search.body).toMatchObject({ query: "beach", databases: ["media"], time_zone: "Europe/Berlin" });
    expect(document.querySelector("mark")?.textContent).toBe("Beach");
    expect(screen.getByText("1 Hit")).toBeTruthy();
  });

  it("keeps the dragged Details column widths in the browser's storage", async () => {
    const wide = vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(800);
    const { runTimers, store } = await open();
    await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
    await runTimers();
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
    const spy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({ width: 100 } as DOMRect);
    const grip = document.querySelector<HTMLElement>('.column-grip[title="Resize column Size"]')!;
    await fireEvent.pointerDown(grip, { pointerId: 1, button: 0, clientX: 0 });
    await fireEvent.pointerMove(grip, { pointerId: 1, clientX: -20, buttons: 1 });
    await fireEvent.pointerUp(grip, { pointerId: 1 });
    spy.mockRestore();
    wide.mockRestore();
    expect(JSON.parse(store.get("locate64:/:column-widths")!)).toEqual({ size: 80 });
  });

  it("offers Download and the link on a selected Hit, enabled with the content Permission", async () => {
    const { runTimers } = await open(true);
    await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
    await runTimers();
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
    await fireEvent.click(document.querySelector<HTMLElement>(".scroller [role=option]")!);
    const bar = screen.getByRole("toolbar", { name: "Actions" });
    const labels = [...bar.querySelectorAll("button")].map((b) => [b.textContent, (b as HTMLButtonElement).disabled]);
    expect(labels).toEqual([
      ["Copy path", false],
      ["Download", false],
      ["Copy link", false],
    ]);
    expect(screen.getByText("1 selected, 2.0 KiB")).toBeTruthy();
  });

  it("disables Download with the model's reason when the User lacks the content Permission", async () => {
    const { runTimers } = await open(false);
    await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
    await runTimers();
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
    await fireEvent.click(document.querySelector<HTMLElement>(".scroller [role=option]")!);
    const download = screen.getByRole("button", { name: "Download" }) as HTMLButtonElement;
    expect(download.disabled).toBe(true);
    expect(download.title).toContain("content");
  });

  it("hints \"indexed size\" on a Size cell by its Folder size, not by its kind, and labels it for a screen reader", async () => {
    const dir = { ...HIT, path: "/pics/Beach", name: "Beach", type: "dir", size: null, folder_size: 3 * 1024 * 1024, entry_count: 4 };
    const file = { ...HIT, path: "/pics/Beach/Beach.jpg", size: 1024 * 1024 };
    const bare = { ...HIT, path: "/pics/Bare", name: "Bare", type: "dir", size: null, folder_size: null, entry_count: null };
    const { runTimers } = await open(true, false, [dir, bare, file]);
    await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
    await runTimers();
    await waitFor(() => screen.getByText("3.0 MiB"));
    const cell = (name: string) =>
      [...document.querySelectorAll<HTMLElement>(".scroller .row")]
        .find((r) => r.querySelector(".name")?.textContent === name)!
        .querySelector<HTMLElement>(".cell:has(> .sr-only)")!;
    expect([dir, bare, file].map((h) => cell(h.name).textContent)).toEqual(["Size: 3.0 MiB indexed size", "Size: ", "Size: 1.0 MiB"]);
    expect([dir, bare, file].map((h) => cell(h.name).getAttribute("title"))).toEqual(["indexed size", null, null]);
    // a folder and the file in it count at their own sizes
    const rowOf = (name: string) => cell(name).closest<HTMLElement>("[role=option]")!;
    await fireEvent.click(rowOf("Beach"));
    await fireEvent.click(rowOf("Beach.jpg"), { ctrlKey: true });
    await waitFor(() => expect(screen.getByText("2 selected, 4.0 MiB")).toBeTruthy());
  });

  it("writes a chip value into the Query through the model", async () => {
    await open();
    await fireEvent.click(screen.getByRole("button", { name: /^Size/ }));
    await fireEvent.input(screen.getByLabelText("Size"), { target: { value: ">1M" } });
    await fireEvent.click(screen.getByRole("button", { name: "OK" }));
    await waitFor(() => expect((screen.getByLabelText("Search files…") as HTMLInputElement).value).toBe("size:>1M"));
    expect(screen.getByRole("button", { name: /^Size: >1M/ })).toBeTruthy();
  });

  it("shows the texts the model's boundary worked out, not ones made up in the page", async () => {
    const { runTimers } = await open();
    await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
    await runTimers();
    await waitFor(() => screen.getByText("2.0 KiB"));
  });

  it("leaves Ctrl+V and Ctrl+A in the Query field to the browser but stops the window's own shortcuts", async () => {
    await open();
    const field = screen.getByLabelText("Search files…");
    // fireEvent returns false when a listener called preventDefault
    expect(await fireEvent.keyDown(field, { key: "v", ctrlKey: true })).toBe(true);
    expect(await fireEvent.keyDown(field, { key: "a", ctrlKey: true })).toBe(true);
    expect(await fireEvent.keyDown(field, { key: "l", ctrlKey: true })).toBe(false);
  });

  it("moves focus to the results on Down, then Space opens the Preview pane", async () => {
    const { runTimers } = await open();
    const field = screen.getByLabelText("Search files…");
    await fireEvent.input(field, { target: { value: "beach" } });
    await runTimers();
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
    expect(document.activeElement).toBe(field);
    await fireEvent.keyDown(field, { key: "ArrowDown" });
    const scroller = document.querySelector(".scroller")!;
    await waitFor(() => expect(document.activeElement).toBe(scroller));
    await fireEvent.keyDown(scroller, { key: " " });
    await waitFor(() => expect(screen.getByRole("complementary", { name: "Preview" })).toBeTruthy());
    await waitFor(() => expect(screen.getByText("hello preview")).toBeTruthy());
    // Esc in the results goes back to the Query
    await fireEvent.keyDown(scroller, { key: "Escape" });
    await waitFor(() => expect(document.activeElement).toBe(field));
  });

  it("forwards keys from wherever the page's focus is: Ctrl+L after a toolbar click goes to the Query", async () => {
    const { runTimers } = await open();
    const field = screen.getByLabelText("Search files…");
    await fireEvent.input(field, { target: { value: "beach" } });
    await runTimers();
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
    await fireEvent.keyDown(field, { key: "ArrowDown" });
    const scroller = document.querySelector(".scroller")!;
    await waitFor(() => expect(document.activeElement).toBe(scroller));
    // A click leaves the page's focus on the button; the model's focus (the results) is applied again.
    const list = screen.getByRole("button", { name: "List" }) as HTMLButtonElement;
    list.focus();
    await fireEvent.click(list);
    await waitFor(() => expect(document.activeElement).toBe(scroller));
    // With the focus on a button, Ctrl+L still reaches the model (and not the browser), and the Query gets the focus.
    list.focus();
    expect(await fireEvent.keyDown(list, { key: "l", ctrlKey: true })).toBe(false);
    await waitFor(() => expect(document.activeElement).toBe(field));
    // Esc and Ctrl+B reach the model from the sidebar's checkbox too
    const box = screen.getByRole("checkbox") as HTMLInputElement;
    await fireEvent.keyDown(field, { key: "ArrowDown" });
    await waitFor(() => expect(document.activeElement).toBe(scroller));
    box.focus();
    expect(await fireEvent.keyDown(box, { key: "Escape" })).toBe(false);
    await waitFor(() => expect(document.activeElement).toBe(field));
    box.focus();
    await fireEvent.keyDown(box, { key: "b", ctrlKey: true });
    await waitFor(() => expect(document.querySelector(".sidebar")).toBeNull());
  });

  it("types a letter into the Query when the page's focus is on a toolbar button, and moves the focus there", async () => {
    await open();
    const field = screen.getByLabelText("Search files…") as HTMLInputElement;
    const list = screen.getByRole("button", { name: "List" }) as HTMLButtonElement;
    list.focus();
    expect(document.activeElement).toBe(list);
    // Let the view that follows the Query's blur reach the page before the key, as in a browser,
    // where the blur and the key press are separate tasks.
    await new Promise((r) => setTimeout(r, 0));
    // the model types the character (and the browser does not)
    expect(await fireEvent.keyDown(list, { key: "x" })).toBe(false);
    await waitFor(() => expect(field.value).toBe("x"));
    await waitFor(() => expect(document.activeElement).toBe(field));
  });

  it("does not pull the Tab focus back when results arrive from a timer or a search page", async () => {
    const { runTimers } = await open();
    await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
    const view = screen.getByRole("button", { name: "List" }) as HTMLButtonElement;
    view.focus();
    // the debounce, the Server search and its page all rebuild the view
    await runTimers();
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
    expect(document.activeElement).toBe(view);
  });

  it("leaves Space on a checkbox to the checkbox, in the results too", async () => {
    const { runTimers } = await open();
    const field = screen.getByLabelText("Search files…");
    await fireEvent.input(field, { target: { value: "beach" } });
    await runTimers();
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
    await fireEvent.keyDown(field, { key: "ArrowDown" });
    const scroller = document.querySelector(".scroller")!;
    await waitFor(() => expect(document.activeElement).toBe(scroller));
    await fireEvent.click(screen.getByRole("button", { name: "Columns and sort" }));
    const created = screen.getByRole("checkbox", { name: "Created" }) as HTMLInputElement;
    created.focus();
    // Space would toggle the Preview pane in the results; on a checkbox it is the checkbox's
    expect(await fireEvent.keyDown(created, { key: " " })).toBe(true);
    expect(screen.queryByRole("complementary", { name: "Preview" })).toBeNull();
    expect(document.activeElement).toBe(created);
  });

  it("keeps the focus where the User put it when Tab leaves the Query on a desktop", async () => {
    await open();
    const field = screen.getByLabelText("Search files…");
    field.focus();
    expect(document.activeElement).toBe(field);
    const list = screen.getByRole("button", { name: "List" }) as HTMLButtonElement;
    // one task, as in a browser: the keydown, then the browser's own Tab
    field.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true }));
    list.focus();
    await tick();
    await new Promise((r) => setTimeout(r, 10));
    expect(document.activeElement).toBe(list);
  });

  it("leaves a button's Enter and Space to the button, and a chip's text field to itself", async () => {
    await open();
    const toggle = screen.getByRole("button", { name: /Sources/ });
    expect(await fireEvent.keyDown(toggle, { key: "Enter" })).toBe(true);
    await fireEvent.click(screen.getByRole("button", { name: /^Size/ }));
    const chipField = screen.getByLabelText("Size");
    expect(await fireEvent.keyDown(chipField, { key: "l", ctrlKey: true })).toBe(true);
  });

  it("asks the Server for the thumbnail size it offers", async () => {
    const { runTimers, requests } = await open();
    await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
    await runTimers();
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
    await fireEvent.click(screen.getByRole("button", { name: "Thumbnails" }));
    const slider = screen.getByRole("slider") as HTMLInputElement;
    await fireEvent.change(slider, { target: { value: "200" } });
    await waitFor(() => expect(requests.some((r) => r.url.includes("/thumbnail?") && r.url.includes("size=256"))).toBe(true));
  });

  it("changes the tiles while the slider is dragged, before it is released", async () => {
    const width = vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(1000);
    try {
      const { runTimers } = await open();
      await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
      await runTimers();
      await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
      await fireEvent.click(screen.getByRole("button", { name: "Thumbnails" }));
      const slider = screen.getByRole("slider") as HTMLInputElement;
      for (const [size, perRow] of [["200", 4], ["210", 4], ["320", 2], ["48", 15]] as const) {
        await fireEvent.input(slider, { target: { value: size } });
        await waitFor(() => expect(document.querySelector<HTMLElement>(".window.grid")!.style.gridTemplateColumns).toMatch(new RegExp(`^repeat\\(${perRow}, `)));
        // the handle stays where the pointer has it
        expect(slider.value).toBe(size);
      }
    } finally {
      width.mockRestore();
    }
  });

  it("grows the tiles to fill the row at every slider size, no room left unused at the right", async () => {
    const width = vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(1000);
    try {
      const { runTimers } = await open();
      await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
      await runTimers();
      await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
      await fireEvent.click(screen.getByRole("button", { name: "Thumbnails" }));
      const slider = screen.getByRole("slider") as HTMLInputElement;
      for (const size of ["48", "100", "150", "200", "320"]) {
        await fireEvent.change(slider, { target: { value: size } });
        await waitFor(() => expect(document.querySelector(".thumb")).not.toBeNull());
        const perRow = Number(document.querySelector<HTMLElement>(".window.grid")!.style.gridTemplateColumns.match(/^repeat\((\d+), /)![1]);
        const cell = parseInt(document.querySelector<HTMLElement>(".thumb")!.style.width);
        expect(1000 - perRow * cell, `size ${size}: ${perRow} tiles of ${cell}px`).toBeGreaterThanOrEqual(0);
        expect(1000 - perRow * cell, `size ${size}: ${perRow} tiles of ${cell}px`).toBeLessThan(perRow);
      }
    } finally {
      width.mockRestore();
    }
  });

  it("moves the selection in the Thumbnails grid as the tiles are laid out: Left/Right a tile, Up/Down a row", async () => {
    const width = vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(1000);
    try {
      const hits = [0, 1, 2, 3, 4, 5].map((i) => ({ ...HIT, path: `/pics/Beach${i}.jpg`, name: `Beach${i}.jpg` }));
      const { runTimers } = await open(true, false, hits);
      const field = screen.getByLabelText("Search files…");
      await fireEvent.input(field, { target: { value: "beach" } });
      await runTimers();
      await waitFor(() => screen.getByText("Beach5.jpg", { exact: false }));
      await fireEvent.click(screen.getByRole("button", { name: "Thumbnails" }));
      await fireEvent.change(screen.getByRole("slider"), { target: { value: "200" } });
      // four tiles a row at 1000px
      await waitFor(() => expect(document.querySelector<HTMLElement>(".window.grid")!.style.gridTemplateColumns).toMatch(/^repeat\(4, /));
      const selected = () => [...document.querySelectorAll(".thumb.selected")].map((t) => t.getAttribute("title"));
      const order = () => [...document.querySelectorAll(".thumb")].map((t) => t.getAttribute("title"));
      field.focus();
      await fireEvent.keyDown(field, { key: "ArrowDown" });
      const scroller = document.querySelector(".scroller")!;
      await waitFor(() => expect(selected()).toEqual([order()[0]]));
      expect(await fireEvent.keyDown(scroller, { key: "ArrowRight" })).toBe(false);
      await waitFor(() => expect(selected()).toEqual([order()[1]]));
      await fireEvent.keyDown(scroller, { key: "ArrowDown" });
      await waitFor(() => expect(selected()).toEqual([order()[5]]));
      await fireEvent.keyDown(scroller, { key: "ArrowLeft" });
      await waitFor(() => expect(selected()).toEqual([order()[4]]));
      await fireEvent.keyDown(scroller, { key: "ArrowUp" });
      await waitFor(() => expect(selected()).toEqual([order()[0]]));
    } finally {
      width.mockRestore();
    }
  });

  it("shows a tile's placeholder until its thumbnail loads, and the whole name as its tooltip", async () => {
    const { runTimers } = await open();
    await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
    await runTimers();
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
    await fireEvent.click(screen.getByRole("button", { name: "Thumbnails" }));
    const img = await waitFor(() => document.querySelector(".thumb img") as HTMLImageElement);
    const square = img.parentElement!;
    expect(square.classList.contains("pending")).toBe(true);
    expect(square.querySelector(".icon")?.textContent).toBe("🖼️");
    expect(square.closest(".thumb")?.getAttribute("title")).toBe("Beach.jpg");
    await waitFor(() => expect(img.getAttribute("src")).toBe("blob:thumbnail"));
    await fireEvent.load(img);
    expect(square.classList.contains("loaded")).toBe(true);
    expect(square.classList.contains("pending")).toBe(false);
  });

  it("switches the page language when the picker changes", async () => {
    await open();
    await fireEvent.change(screen.getByLabelText("Language"), { target: { value: "de" } });
    await waitFor(() => expect(screen.getByText("Suchsyntax")).toBeTruthy());
  });
});

describe.skipIf(!built)("the phone layout renders the model's sheets and two-line rows", () => {
  async function results() {
    const opened = await open(true, true);
    await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
    await opened.runTimers();
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
    return opened;
  }

  it("has no Details table and no Details button, and no sidebar or Preview until a sheet opens", async () => {
    await results();
    expect(document.querySelector(".window-layout.phone")).not.toBeNull();
    expect(document.querySelector(".details-header")).toBeNull();
    expect([...document.querySelectorAll(".segmented button")].map((b) => b.textContent)).toEqual(["List", "Thumbnails"]);
    expect(document.querySelector(".sidebar")).toBeNull();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("keeps the Thumbnails slider out of the toolbar, in the View menu, where it steps between rows the tiles fill", async () => {
    const width = vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(375);
    const inner = window.innerWidth;
    window.innerWidth = 375;
    try {
      const opened = await results();
      opened.host.send({ ViewSwitched: "thumbnails" });
      await waitFor(() => expect(document.querySelector(".thumb")).not.toBeNull());
      // the Query keeps the toolbar's width
      expect(document.querySelector('.toolbar input[type="range"]')).toBeNull();
      await fireEvent.click(screen.getByRole("button", { name: "View" }));
      const slider = screen.getByRole("slider", { name: "Thumbnail size" }) as HTMLInputElement;
      // one position per column count: 1 to 5 tiles a row on a 375px phone
      expect([slider.min, slider.max, slider.step]).toEqual(["0", "4", "1"]);
      for (const [position, perRow] of [["0", 5], ["2", 3], ["4", 1]] as const) {
        await fireEvent.input(slider, { target: { value: position } });
        await waitFor(() => expect(document.querySelector<HTMLElement>(".window.grid")!.style.gridTemplateColumns).toMatch(new RegExp(`^repeat\\(${perRow}, `)));
        const cell = parseInt(document.querySelector<HTMLElement>(".thumb")!.style.width);
        expect(375 - perRow * cell).toBeGreaterThanOrEqual(0);
        expect(375 - perRow * cell).toBeLessThan(perRow);
      }
    } finally {
      window.innerWidth = inner;
      width.mockRestore();
    }
  });

  it("shows each Hit on two lines: the name with its icon, then path, size and date", async () => {
    await results();
    const row = document.querySelector(".row.two-line")!;
    expect(row.querySelector(".name")?.textContent).toBe("Beach.jpg");
    const date = new Intl.DateTimeFormat("en", { dateStyle: "medium" }).format(new Date(1_700_000_000 * 1000));
    expect(row.querySelector(".second-line")?.textContent).toBe(`/pics/Beach.jpg · 2.0 KiB · ${date}`);
  });

  it("shows a folder's Folder size in the second line", async () => {
    const dir = { ...HIT, path: "/pics/Beach", name: "Beach", type: "dir", size: null, folder_size: 3 * 1024 * 1024, entry_count: 4 };
    const opened = await open(true, true, [dir]);
    await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
    await opened.runTimers();
    await waitFor(() => document.querySelector(".row.two-line .second-line")!);
    const date = new Intl.DateTimeFormat("en", { dateStyle: "medium" }).format(new Date(1_700_000_000 * 1000));
    expect(document.querySelector(".row.two-line .second-line")?.textContent).toBe(`/pics/Beach · 3.0 MiB · ${date}`);
  });

  it("opens Sources and Preview as sheets, one at a time, and Esc closes the open one", async () => {
    await results();
    await fireEvent.click(screen.getByRole("button", { name: /Sources/ }));
    const sources = screen.getByRole("dialog", { name: "Sources" });
    expect(sources.querySelector(".sidebar")).not.toBeNull();
    await fireEvent.click(screen.getByRole("button", { name: "Preview" }));
    await waitFor(() => expect(screen.getByRole("dialog", { name: "Preview" })).toBeTruthy());
    expect(screen.queryByRole("dialog", { name: "Sources" })).toBeNull();
    expect(document.querySelector(".resize-handle")).toBeNull();
    await fireEvent.keyDown(document.body, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("gives the open sheet the focus, not the Query, and makes the rest of the page inert", async () => {
    await results();
    const field = screen.getByLabelText("Search files…");
    await fireEvent.click(screen.getByRole("button", { name: /Sources/ }));
    const dialog = screen.getByRole("dialog", { name: "Sources" });
    await waitFor(() => expect(document.activeElement).toBe(dialog));
    expect(document.activeElement).not.toBe(field);
    expect((document.querySelector(".underlay") as HTMLElement & { inert: boolean }).inert).toBe(true);
    // one label for the dialog, from its heading
    expect(dialog.getAttribute("aria-labelledby")).toBeTruthy();
    expect(dialog.querySelector("aside")?.hasAttribute("aria-label")).toBe(false);
    // Tab stays inside the sheet
    const last = [...dialog.querySelectorAll<HTMLElement>("button, input")].at(-1)!;
    last.focus();
    expect(await fireEvent.keyDown(last, { key: "Tab" })).toBe(false);
    expect(dialog.contains(document.activeElement)).toBe(true);
    // closing gives the page its focus back
    await fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect((document.querySelector(".underlay") as HTMLElement & { inert: boolean }).inert).toBe(false);
    // not into the Query: that would raise the soft keyboard
    await waitFor(() => expect(document.activeElement).toBe(document.querySelector(".scroller")));
    expect(document.activeElement).not.toBe(field);
  });

  it("never puts the focus into the Query by itself: not after a view-mode, Save or filter tap, nor when a sheet closes", async () => {
    await results();
    const field = screen.getByLabelText("Search files…");
    // typing put the focus in the field; the User dismisses the keyboard
    (document.activeElement as HTMLElement).blur();
    expect(document.activeElement).not.toBe(field);
    await fireEvent.click(screen.getByRole("button", { name: "Thumbnails" }));
    expect(document.activeElement).not.toBe(field);
    await fireEvent.click(screen.getByRole("button", { name: "Save search" }));
    await fireEvent.click(screen.getAllByRole("menuitem")[0]!);
    expect(document.activeElement).not.toBe(field);
    await fireEvent.click(screen.getByRole("button", { name: "+ filter" }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Created" }));
    expect(document.activeElement).not.toBe(field);
    await fireEvent.click(screen.getByRole("button", { name: /Sources/ }));
    await fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).not.toBe(field);
  });

  it("does not raise the keyboard when a chip is applied or cleared on a phone", async () => {
    await open(true, true);
    const field = screen.getByLabelText("Search files…");
    await fireEvent.click(screen.getByRole("button", { name: /^Size/ }));
    await fireEvent.input(screen.getByLabelText("Size"), { target: { value: ">1M" } });
    await fireEvent.click(screen.getByRole("button", { name: "OK" }));
    await waitFor(() => expect(field).toHaveProperty("value", "size:>1M"));
    expect(document.activeElement).not.toBe(field);
    await fireEvent.click(screen.getByRole("button", { name: /^Size: >1M/ }));
    await fireEvent.click(screen.getByRole("button", { name: "Clear" }));
    await waitFor(() => expect(field).toHaveProperty("value", ""));
    expect(document.activeElement).not.toBe(field);
  });

  it("lets the focus leave the Query when a button is tapped after it, without taking it back", async () => {
    await results();
    const field = screen.getByLabelText("Search files…");
    field.focus(); // the User taps the field
    expect(document.activeElement).toBe(field);
    const list = screen.getByRole("button", { name: "List" }) as HTMLButtonElement;
    list.focus();
    await fireEvent.click(list);
    expect(document.activeElement).not.toBe(field);
  });

  it("leaves the focus on the control a phone's User tapped after the Query, and the model's focus becomes the results", async () => {
    const { host } = await open(true, true);
    const field = screen.getByLabelText("Search files…");
    await fireEvent.click(screen.getByRole("button", { name: /^Size/ }));
    const chipInput = screen.getByLabelText("Size") as HTMLInputElement;
    field.focus();
    expect(host.view().focus).toBe("Query");
    chipInput.focus();
    await tick();
    await new Promise((r) => setTimeout(r, 10));
    expect(document.activeElement).toBe(chipInput);
    expect(host.view().focus).toBe("Results");
  });

  it("asks for the Query only when told to (Ctrl+L)", async () => {
    await results();
    const field = screen.getByLabelText("Search files…");
    await fireEvent.keyDown(document.body, { key: "l", ctrlKey: true });
    await waitFor(() => expect(document.activeElement).toBe(field));
  });

  it("closes a sheet once when its backdrop and its button are both tapped", async () => {
    const { host } = await results();
    await fireEvent.click(screen.getByRole("button", { name: /Sources/ }));
    await fireEvent.click(document.querySelector(".sheet-backdrop")!);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    // the second tap of the pair arrives late: it must not reopen the sheet, nor close another
    host.send({ SheetClosed: "Sources" });
    host.send("PreviewToggled");
    host.send({ SheetClosed: "Sources" });
    await waitFor(() => expect(screen.getByRole("dialog", { name: "Preview" })).toBeTruthy());
  });

  it("offers the view modes the model lists", async () => {
    await open(true, true);
    expect([...document.querySelectorAll(".segmented button")].map((b) => b.textContent)).toEqual(["List", "Thumbnails"]);
  });

  it("keeps the session when the layout changes under it", async () => {
    const { host } = await results();
    host.send({ PhoneLayoutChanged: false });
    await waitFor(() => expect(document.querySelector(".window-layout.phone")).toBeNull());
    expect(document.querySelector<HTMLInputElement>(".query")!.value).toBe("beach");
    expect(screen.getByText("Beach.jpg", { exact: false })).toBeTruthy();
    expect([...document.querySelectorAll(".segmented button")].map((b) => b.textContent)).toEqual(["Details", "List", "Thumbnails"]);
  });

  it("opens the context menu on a long touch, as the contextmenu event would, and not on a short tap", async () => {
    await results();
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      const row = document.querySelector<HTMLElement>(".scroller [role=option]")!;
      await fireEvent.pointerDown(row, { pointerType: "touch", clientX: 5, clientY: 5 });
      await vi.advanceTimersByTimeAsync(600);
      expect(document.querySelector(".context-menu")).not.toBeNull();
      // the lift of that touch is not a tap
      await fireEvent.pointerUp(row, { pointerType: "touch" });
      await fireEvent.click(row);
      expect(document.querySelector(".context-menu")).not.toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not open it when the finger moves or lifts early", async () => {
    await results();
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      const row = document.querySelector<HTMLElement>(".scroller [role=option]")!;
      await fireEvent.pointerDown(row, { pointerType: "touch", clientX: 5, clientY: 5 });
      await fireEvent.pointerMove(row, { pointerType: "touch", clientX: 5, clientY: 40 });
      await vi.advanceTimersByTimeAsync(600);
      expect(document.querySelector(".context-menu")).toBeNull();
      await fireEvent.pointerDown(row, { pointerType: "touch", clientX: 5, clientY: 5 });
      await vi.advanceTimersByTimeAsync(200);
      await fireEvent.pointerUp(row, { pointerType: "touch" });
      await vi.advanceTimersByTimeAsync(600);
      expect(document.querySelector(".context-menu")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("closes a sheet from its close button", async () => {
    await results();
    await fireEvent.click(screen.getByRole("button", { name: /Sources/ }));
    await fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("puts the Action bar after the results, for the bottom of the screen", async () => {
    await results();
    await fireEvent.click(document.querySelector<HTMLElement>(".scroller [role=option]")!);
    const bar = screen.getByRole("toolbar", { name: "Actions" });
    const body = document.querySelector(".body")!;
    expect(body.compareDocumentPosition(bar) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(bar.querySelectorAll("button").length).toBeGreaterThan(0);
  });

  it("opens the chip editor below the row of chips, which scrolls sideways", async () => {
    await open(true, true);
    await fireEvent.click(screen.getByRole("button", { name: /^Size/ }));
    const chips = document.querySelector(".chips")!;
    const editor = document.querySelector(".chip-editor")!;
    expect(chips.contains(editor)).toBe(false);
    expect(chips.compareDocumentPosition(editor) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("hangs a chip's editor from the row, outside the scrolling chips, on a desktop too", async () => {
    await open(true, false);
    await fireEvent.click(screen.getByRole("button", { name: /^Size/ }));
    expect(document.querySelector(".chips .chip-editor")).toBeNull();
    expect(document.querySelector(".chip-row > .chip-editor")).not.toBeNull();
  });

  it("keeps the desktop layout on a desktop", async () => {
    await open(true, false);
    expect(document.querySelector(".window-layout.phone")).toBeNull();
    expect(document.querySelector(".sidebar")).not.toBeNull();
  });
});

describe.skipIf(!built)("Web links in the search window", () => {
  const LINKED = { ...HIT, web_link: "https://files.example/media/pics/Beach.jpg" };
  const PLAIN = { ...HIT, path: "/pics/Plain.jpg", name: "Plain.jpg" };

  async function search(hits: object[], written: string[] = []) {
    const { runTimers } = await open(true, false, hits, written);
    await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "jpg" } });
    await runTimers();
    await waitFor(() => screen.getByText(hits.length > 1 ? "2 Hits" : "1 Hit"));
  }
  const rowOf = (name: string) =>
    [...document.querySelectorAll<HTMLElement>(".scroller [role=option]")].find((r) => r.querySelector(".name")?.textContent === name)!;

  it("marks only the Hit that has a Web link with a globe", async () => {
    await search([LINKED, PLAIN]);
    expect(within(rowOf("Beach.jpg")).getByRole("img", { name: "Web link" })).toBeTruthy();
    expect(within(rowOf("Plain.jpg")).queryByRole("img", { name: "Web link" })).toBeNull();
  });

  it("opens the address in a new window without an opener from Open in browser", async () => {
    const opened = vi.spyOn(window, "open").mockReturnValue(null);
    try {
      await search([LINKED]);
      await fireEvent.click(rowOf("Beach.jpg"));
      await fireEvent.click(screen.getByRole("button", { name: "Open in browser" }));
      expect(opened).toHaveBeenCalledExactlyOnceWith("https://files.example/media/pics/Beach.jpg", "_blank", "noopener");
    } finally {
      opened.mockRestore();
    }
  });

  it("writes the address to the clipboard from Copy web link", async () => {
    const written: string[] = [];
    await search([LINKED], written);
    await fireEvent.click(rowOf("Beach.jpg"));
    await fireEvent.click(screen.getByRole("button", { name: "Copy web link" }));
    await waitFor(() => expect(written).toEqual(["https://files.example/media/pics/Beach.jpg"]));
  });

  it("offers neither action for a Hit without a Web link", async () => {
    await search([PLAIN]);
    await fireEvent.click(rowOf("Plain.jpg"));
    expect(screen.queryByRole("button", { name: "Open in browser" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Copy web link" })).toBeNull();
  });
});

// The jsdom has no layout, but it cascades the stylesheet: a band's `height` and a notice's `position` are what the page decides.
function useAppCss() {
  const style = document.createElement("style");
  style.textContent = readFileSync(join(process.cwd(), "src/app.css"), "utf8");
  document.head.appendChild(style);
  stops.push(() => style.remove());
}

async function searched(...args: Parameters<typeof open>) {
  const opened = await open(...args);
  await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
  await opened.runTimers();
  await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
  return opened;
}

describe.skipIf(!built)("the search window is laid out like the desktop", () => {
  const BANDS = [".menu-bar", ".toolbar", ".chip-row", ".status-bar"];
  const heights = () => BANDS.map((b) => getComputedStyle(document.querySelector(b)!).height);

  it("gives the menu bar, toolbar, chip row and status bar a fixed height each", async () => {
    useAppCss();
    await open();
    for (const h of heights()) expect(h).toMatch(/^\d+px$/);
  });

  it("keeps every band's height when a notice, a Query error and a long status appear", async () => {
    useAppCss();
    const { notice, host } = await searched();
    const before = heights();
    await notice("The Server could not be reached, please check the connection and try again later, this is long.");
    expect(heights()).toEqual(before);
    expect(getComputedStyle(document.querySelector(".notice.banner")!).position).toBe("absolute");
    host.send({ QueryChanged: "size:>1M (" });
    await waitFor(() => expect(document.querySelector(".query-error")).not.toBeNull());
    expect(heights()).toEqual(before);
    expect(getComputedStyle(document.querySelector(".toolbar-overlays")!).position).toBe("absolute");
    host.send("SelectAll");
    // a status line far longer than the bar stays in its band
    document.querySelector(".status-bar span")!.textContent = "x".repeat(2000);
    expect(heights()).toEqual(before);
    const bar = getComputedStyle(document.querySelector(".status-bar")!);
    expect([bar.overflow, bar.whiteSpace]).toEqual(["hidden", "nowrap"]);
  });

  it("clears the Query with the × and keeps the focus in the field", async () => {
    await searched();
    const field = screen.getByLabelText("Search files…") as HTMLInputElement;
    await fireEvent.click(screen.getByRole("button", { name: "Clear Query" }));
    await waitFor(() => expect(field.value).toBe(""));
    expect(document.activeElement).toBe(field);
  });

  it("clears the Query with Escape in the field and keeps the focus there", async () => {
    await searched();
    const field = screen.getByLabelText("Search files…") as HTMLInputElement;
    field.focus();
    await fireEvent.keyDown(field, { key: "Escape" });
    await waitFor(() => expect(field.value).toBe(""));
    expect(document.activeElement).toBe(field);
  });
});

describe.skipIf(!built)("a running search shows busy feedback after a short delay", () => {
  const spinner = () => within(document.querySelector<HTMLElement>(".status-bar")!).queryByText("Searching\u2026");

  it("dims the Hits and shows a spinner in the status bar after 150 ms, and removes both when the search ends", async () => {
    const { runTimers } = await open();
    await fireEvent.input(screen.getByLabelText("Search files\u2026"), { target: { value: "beach" } });
    // the debounce has not fired: the search is pending
    expect(spinner()).toBeNull();
    await waitFor(() => expect(spinner()).not.toBeNull(), { timeout: 1000 });
    expect(document.querySelector(".status-bar [aria-hidden=true].spinner")).not.toBeNull();
    expect(document.querySelector(".main.busy")).not.toBeNull();
    await runTimers();
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
    await waitFor(() => expect(spinner()).toBeNull());
    expect(document.querySelector(".main.busy")).toBeNull();
  });

  it("shows nothing for a search that answers within the delay", async () => {
    const { runTimers } = await open();
    await fireEvent.input(screen.getByLabelText("Search files\u2026"), { target: { value: "beach" } });
    expect(spinner()).toBeNull();
    await runTimers();
    expect(spinner()).toBeNull();
    await waitFor(() => screen.getByText("Beach.jpg", { exact: false }));
    expect(spinner()).toBeNull();
    expect(document.querySelector(".main.busy")).toBeNull();
    await new Promise((r) => setTimeout(r, 250));
    expect(spinner()).toBeNull();
    expect(document.querySelector(".main.busy")).toBeNull();
  });

  it("still shows the spinner 150 ms after the search began when new views keep arriving meanwhile", async () => {
    const { notice } = await open();
    await fireEvent.input(screen.getByLabelText("Search files\u2026"), { target: { value: "beach" } });
    // a stream's batches: a new view every 80 ms, searching stays true
    for (const text of ["a", "b", "c"]) {
      await new Promise((r) => setTimeout(r, 80));
      await notice(text);
    }
    expect(spinner()).not.toBeNull();
  });
});

describe.skipIf(!built)("a Hit whose content is not allowed has a locked Preview", () => {
  async function previewed(...args: Parameters<typeof open>) {
    const opened = await searched(...args);
    await fireEvent.click(document.querySelector<HTMLElement>(".scroller [role=option]")!);
    await fireEvent.click(screen.getByRole("button", { name: /^Preview/ }));
    return opened;
  }

  it("tells the Guest to sign in, offers Sign in, and asks the Server for nothing", async () => {
    const { requests } = await previewed(false, false, [HIT], [], "guest");
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    expect(pane.textContent).toContain("Sign in to see its content");
    expect(within(pane).getByRole("button", { name: "Sign in" })).toBeTruthy();
    expect(requests.some((r) => r.url.includes("/preview"))).toBe(false);
  });

  it("tells a User to ask the Admin, without a Sign in", async () => {
    await previewed(false);
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    expect(pane.textContent).toContain("Ask the Admin");
    expect(within(pane).queryByRole("button", { name: "Sign in" })).toBeNull();
  });

  it("locks the Preview when the Server refuses the content, and keeps the Web link", async () => {
    await previewed(true, false, [{ ...HIT, web_link: "https://files.example/Beach.jpg" }], [], "user", 403);
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    await waitFor(() => expect(pane.textContent).toContain("Ask the Admin"));
    // the button asks the model, whose host opens the address (the one gate on it)
    const opened = vi.spyOn(window, "open").mockReturnValue(null);
    try {
      await fireEvent.click(within(pane).getByRole("button", { name: "Open in browser" }));
      expect(opened).toHaveBeenCalledExactlyOnceWith("https://files.example/Beach.jpg", "_blank", "noopener");
    } finally {
      opened.mockRestore();
    }
  });
});

describe.skipIf(!built)("the Viewer shows a picture or a video large, over the window", () => {
  const hit = (name: string, size: number) => ({ ...HIT, path: `/pics/${name}`, name, size, name_match_ranges: [[0, 5]] });
  const HITS = [hit("beach-a.png", 3000), hit("beach-b.txt", 2000), hit("beach-c.mp4", 1000)];

  async function searched(hits: object[] = HITS) {
    const opened = await open(true, false, hits);
    await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "beach" } });
    await opened.runTimers();
    await waitFor(() => expect(document.querySelectorAll(".scroller [role=option]")).toHaveLength(hits.length));
    return opened;
  }
  const rowOf = (name: string) =>
    [...document.querySelectorAll<HTMLElement>(".scroller [role=option]")].find((r) => r.querySelector(".name")?.textContent === name)!;
  const names = () => [...document.querySelectorAll<HTMLElement>(".scroller [role=option] .name")].map((n) => n.textContent);
  const dialog = () => screen.queryByRole("dialog");
  /** A click on the focused Hit's icon, where the magnifier shows while the pointer is over it. */
  const view = async (name: string) => fireEvent.click(await waitFor(() => rowOf(name).querySelector<HTMLElement>(".view-spot")!));

  it("opens on a click on the focused picture's icon, shows the picture from the Server's content URL, and closes with Escape", async () => {
    await searched();
    const row = rowOf("beach-a.png");
    await fireEvent.click(row);
    await view("beach-a.png");
    const viewer = await screen.findByRole("dialog", { name: "beach-a.png" });
    expect(viewer.getAttribute("aria-modal")).toBe("true");
    await waitFor(() => expect(viewer.querySelector("img")).not.toBeNull());
    expect(viewer.querySelector("img")!.getAttribute("src")).toContain("/content?");
    expect(viewer.querySelector("img")!.getAttribute("src")).toContain("beach-a.png");
    expect(within(viewer).getByText(`${names().indexOf("beach-a.png") + 1} of 3`)).toBeTruthy();
    // the window behind takes no keys and no clicks
    expect((document.querySelector(".underlay") as HTMLElement & { inert: boolean }).inert).toBe(true);
    await fireEvent.keyDown(viewer, { key: "Escape" });
    await waitFor(() => expect(dialog()).toBeNull());
    expect((document.querySelector(".underlay") as HTMLElement & { inert: boolean }).inert).toBe(false);
  });

  it("closes when a new Query's answer lacks the focused Hit, and the focus goes back to the results list", async () => {
    const hits: object[] = [...HITS];
    const opened = await searched(hits);
    await fireEvent.click(rowOf("beach-a.png"));
    await view("beach-a.png");
    await screen.findByRole("dialog", { name: "beach-a.png" });
    hits.length = 0;
    await fireEvent.input(screen.getByLabelText("Search files…"), { target: { value: "nothing" } });
    await opened.runTimers();
    await waitFor(() => expect(dialog()).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(document.querySelector(".scroller")));
  });

  it("closes with Escape wherever the focus is, and the window takes the keys again", async () => {
    await searched();
    await fireEvent.click(rowOf("beach-a.png"));
    await view("beach-a.png");
    await screen.findByRole("dialog", { name: "beach-a.png" });
    // the focus left the dialog (a button that turned disabled under it): the key reaches only the page
    (document.activeElement as HTMLElement | null)?.blur();
    await fireEvent.keyDown(document.body, { key: "Escape" });
    await waitFor(() => expect(dialog()).toBeNull());
  });

  it("opens the focused picture or video with Enter, but not a file it cannot show", async () => {
    await searched();
    await fireEvent.click(rowOf("beach-b.txt"));
    await fireEvent.keyDown(rowOf("beach-b.txt"), { key: "Enter" });
    await tick();
    expect(dialog()).toBeNull();
    await fireEvent.click(rowOf("beach-c.mp4"));
    await fireEvent.keyDown(rowOf("beach-c.mp4"), { key: "Enter" });
    const viewer = await screen.findByRole("dialog", { name: "beach-c.mp4" });
    await waitFor(() => expect(viewer.querySelector("video[controls]")).not.toBeNull());
  });

  it("opens only the focused Hit, with a click on its icon, and offers nothing for a file it cannot show", async () => {
    await searched();
    // the first click focuses the Hit, even on its icon, and does not open it
    await fireEvent.click(rowOf("beach-a.png").querySelector(".icon")!);
    await tick();
    expect(dialog()).toBeNull();
    // a click elsewhere on the focused row keeps it a plain click
    await waitFor(() => expect(rowOf("beach-a.png").querySelector(".view-spot")).not.toBeNull());
    await fireEvent.click(rowOf("beach-a.png").querySelector(".name")!);
    await fireEvent.dblClick(rowOf("beach-a.png"));
    await tick();
    expect(dialog()).toBeNull();
    // only the focused Hit has the spot
    expect(rowOf("beach-c.mp4").querySelector(".view-spot")).toBeNull();
    await fireEvent.click(rowOf("beach-b.txt"));
    await waitFor(() => expect(rowOf("beach-a.png").querySelector(".view-spot")).toBeNull());
    expect(rowOf("beach-b.txt").querySelector(".view-spot")).toBeNull();
    // a click on the focused one's icon with a modifier only selects
    await fireEvent.click(rowOf("beach-c.mp4"));
    await fireEvent.click(await waitFor(() => rowOf("beach-c.mp4").querySelector(".view-spot")!), { ctrlKey: true });
    await tick();
    expect(dialog()).toBeNull();
  });

  it("offers no magnifier and does not open while more than one Hit is selected", async () => {
    await searched();
    await fireEvent.click(rowOf("beach-a.png"));
    await fireEvent.click(rowOf("beach-c.mp4"), { ctrlKey: true });
    await waitFor(() => expect(rowOf("beach-c.mp4").classList.contains("focused")).toBe(true));
    await waitFor(() => expect(document.querySelectorAll(".scroller [role=option].selected")).toHaveLength(2));
    expect(document.querySelector(".scroller .view-spot")).toBeNull();
    // a plain click on the focused one's icon selects only it; the next one opens it
    await fireEvent.click(rowOf("beach-c.mp4").querySelector(".icon")!);
    await tick();
    expect(dialog()).toBeNull();
    await view("beach-c.mp4");
    await screen.findByRole("dialog", { name: "beach-c.mp4" });
  });

  it("opens a focused tile's picture with a click on it, the first click only focuses it", async () => {
    await searched();
    await fireEvent.click(screen.getByRole("button", { name: "Thumbnails" }));
    const tile = () => [...document.querySelectorAll<HTMLElement>(".scroller .thumb")].find((r) => r.querySelector(".name")?.textContent === "beach-a.png")!;
    await waitFor(() => expect(tile()).toBeTruthy());
    expect(tile().querySelector(".view-hint")).toBeNull();
    await fireEvent.click(tile().querySelector(".thumb-image img")!);
    await tick();
    expect(dialog()).toBeNull();
    await waitFor(() => expect(tile().querySelector(".thumb-image.view-spot .view-hint")).not.toBeNull());
    await fireEvent.click(tile().querySelector(".thumb-image img")!);
    await screen.findByRole("dialog", { name: "beach-a.png" });
  });

  it("goes to the next and previous Hit it can show with the arrow keys and the buttons, past the ones it cannot, and the list's focus follows", async () => {
    await searched();
    const viewable = names().filter((n) => !n!.endsWith(".txt"));
    await fireEvent.click(rowOf(viewable[0]!));
    await view(viewable[0]!);
    let viewer = await screen.findByRole("dialog", { name: viewable[0] });
    expect((within(viewer).getByRole("button", { name: "Previous" }) as HTMLButtonElement).disabled).toBe(names()[0] === viewable[0]);
    await fireEvent.keyDown(viewer, { key: "ArrowRight" });
    viewer = await screen.findByRole("dialog", { name: viewable[1] });
    expect(rowOf(viewable[1]!).classList.contains("focused")).toBe(true);
    expect((within(viewer).getByRole("button", { name: "Next" }) as HTMLButtonElement).disabled).toBe(names()[2] === viewable[1]);
    await fireEvent.click(within(viewer).getByRole("button", { name: "Previous" }));
    viewer = await screen.findByRole("dialog", { name: viewable[0] });
    await fireEvent.keyDown(viewer, { key: "ArrowDown" });
    await screen.findByRole("dialog", { name: viewable[1] });
    await fireEvent.keyDown(screen.getByRole("dialog"), { key: "ArrowUp" });
    await screen.findByRole("dialog", { name: viewable[0] });
    // closing leaves the focus on the Hit seen last
    await fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(dialog()).toBeNull());
    expect(rowOf(viewable[0]!).classList.contains("focused")).toBe(true);
  });

  it("switches a picture between Fit and its own size with a single click", async () => {
    await searched();
    await fireEvent.click(rowOf("beach-a.png"));
    await view("beach-a.png");
    const viewer = await screen.findByRole("dialog", { name: "beach-a.png" });
    await waitFor(() => expect(viewer.querySelector("img")).not.toBeNull());
    const img = viewer.querySelector("img")!;
    const stage = viewer.querySelector(".viewer-stage")!;
    await fireEvent.click(img);
    expect(stage.classList.contains("actual")).toBe(true);
    expect(within(viewer).getByRole("button", { name: "Fit to window" }).getAttribute("aria-pressed")).toBe("true");
    await fireEvent.click(img);
    expect(stage.classList.contains("actual")).toBe(false);
    // a click on the picture is not a click beside it: the Viewer stays open
    expect(dialog()).not.toBeNull();
  });

  it("moves a zoomed-in picture larger than the window with the mouse held down, and that drag neither zooms out nor closes", async () => {
    await searched();
    await fireEvent.click(rowOf("beach-a.png"));
    await view("beach-a.png");
    const viewer = await screen.findByRole("dialog", { name: "beach-a.png" });
    await waitFor(() => expect(viewer.querySelector("img")).not.toBeNull());
    const img = viewer.querySelector("img")!;
    const stage = viewer.querySelector<HTMLElement>(".viewer-stage")!;
    // jsdom lays out nothing: the stage holds a picture twice its size
    Object.defineProperties(stage, {
      clientWidth: { value: 400, configurable: true },
      clientHeight: { value: 300, configurable: true },
      scrollWidth: { value: 800, configurable: true },
      scrollHeight: { value: 600, configurable: true },
    });
    await fireEvent.click(img);
    await waitFor(() => expect(stage.classList.contains("pannable")).toBe(true));
    stage.scrollLeft = 100;
    stage.scrollTop = 100;
    await fireEvent.pointerDown(img, { pointerId: 1, pointerType: "mouse", button: 0, clientX: 200, clientY: 200 });
    await fireEvent.pointerMove(img, { pointerId: 1, pointerType: "mouse", clientX: 150, clientY: 170 });
    expect([stage.scrollLeft, stage.scrollTop]).toEqual([150, 130]);
    await fireEvent.pointerUp(img, { pointerId: 1, pointerType: "mouse", clientX: 150, clientY: 170 });
    await fireEvent.click(img);
    expect(stage.classList.contains("actual")).toBe(true);
    // a drag that ends beside the picture does not close the Viewer either
    await fireEvent.pointerDown(img, { pointerId: 2, pointerType: "mouse", button: 0, clientX: 200, clientY: 200 });
    await fireEvent.pointerMove(stage, { pointerId: 2, pointerType: "mouse", clientX: 100, clientY: 200 });
    await fireEvent.pointerUp(stage, { pointerId: 2, pointerType: "mouse", clientX: 100, clientY: 200 });
    expect([stage.scrollLeft, stage.scrollTop]).toEqual([250, 130]);
    await fireEvent.click(stage);
    expect(dialog()).not.toBeNull();
    // a plain click on the picture still zooms out
    await fireEvent.pointerDown(img, { pointerId: 3, pointerType: "mouse", button: 0, clientX: 200, clientY: 200 });
    await fireEvent.pointerUp(img, { pointerId: 3, pointerType: "mouse", clientX: 200, clientY: 200 });
    await fireEvent.click(img);
    expect(stage.classList.contains("actual")).toBe(false);
  });

  it("zooms out, and does not close, on a click on a zoomed-in picture the stage took the pointer of", async () => {
    await searched();
    await fireEvent.click(rowOf("beach-a.png"));
    await view("beach-a.png");
    const viewer = await screen.findByRole("dialog", { name: "beach-a.png" });
    await waitFor(() => expect(viewer.querySelector("img")).not.toBeNull());
    const img = viewer.querySelector("img")!;
    const stage = viewer.querySelector<HTMLElement>(".viewer-stage")!;
    Object.defineProperties(stage, {
      clientWidth: { value: 400, configurable: true },
      clientHeight: { value: 300, configurable: true },
      scrollWidth: { value: 800, configurable: true },
      scrollHeight: { value: 600, configurable: true },
    });
    await fireEvent.click(img);
    await waitFor(() => expect(stage.classList.contains("pannable")).toBe(true));
    // the stage captured the pointer on the press, so a browser sends the press's release and click to it
    await fireEvent.pointerDown(img, { pointerId: 1, pointerType: "mouse", button: 0, clientX: 200, clientY: 200 });
    await fireEvent.pointerUp(stage, { pointerId: 1, pointerType: "mouse", button: 0, clientX: 200, clientY: 200 });
    await fireEvent.click(stage);
    expect(dialog()).not.toBeNull();
    expect(stage.classList.contains("actual")).toBe(false);
    // a click beside the picture still closes
    await fireEvent.pointerDown(stage, { pointerId: 2, pointerType: "mouse", button: 0, clientX: 5, clientY: 5 });
    await fireEvent.pointerUp(stage, { pointerId: 2, pointerType: "mouse", button: 0, clientX: 5, clientY: 5 });
    await fireEvent.click(stage);
    await waitFor(() => expect(dialog()).toBeNull());
  });

  it("offers Download of the file shown", async () => {
    await searched();
    await fireEvent.click(rowOf("beach-a.png"));
    await view("beach-a.png");
    const viewer = await screen.findByRole("dialog", { name: "beach-a.png" });
    const download = within(viewer).getByRole("link", { name: "Download" });
    expect(download.getAttribute("href")).toContain("download=1");
    expect(download.getAttribute("download")).toBe("beach-a.png");
  });
});
