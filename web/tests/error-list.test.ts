import { fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { readFileSync } from "node:fs";
import { zstdCompressSync } from "node:zlib";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import ErrorListDialog from "../src/components/admin/ErrorListDialog.svelte";
import { createErrorListModel, offsetAt, rowWindow, scrollTopAt, scrollTopOf } from "../src/lib/error-list";
import { setLanguage } from "../src/lib/i18n.svelte";
import { toast } from "../src/lib/toast.svelte";
import { BASE, built, json, openSettings, settle, wasmFile } from "./settings-support";

/** The models made, counted around the real class. */
const made = vi.hoisted(() => [] as unknown[]);
vi.mock("../src/lib/wasm/locate64_wasm.js", async (importOriginal) => {
  const real = await importOriginal<any>();
  class Counted extends real.ErrorListModel {
    constructor(bytes: Uint8Array) {
      super(bytes);
      made.push(this);
    }
  }
  return { ...real, ErrorListModel: Counted };
});

const ratio = window.devicePixelRatio;
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  window.devicePixelRatio = ratio;
  made.length = 0;
});

/** An Error list file as the Server serves it. */
function listBytes(errors: [string, string][]): Uint8Array<ArrayBuffer> {
  const text = `locate64-errors 1 18446744073709551615 ${errors.length}\n` + errors.map(([path, message]) => `  ${path}: ${message}\n`).join("");
  return new Uint8Array(zstdCompressSync(Buffer.from(text)));
}

const SOME: [string, string][] = [
  ["/srv/docs/a", "Permission denied"],
  ["/srv/docs/b", "Permission denied"],
  ["/mnt/dead/x", "Input/output error"],
];
/** One folder with more errors than any screen holds. */
const MANY: [string, string][] = Array.from({ length: 5000 }, (_, i) => [`/srv/big/file-${String(i).padStart(5, "0")}`, "Permission denied"]);

function show(fetcher: (url: string, init?: RequestInit) => Promise<Response>) {
  const onclose = vi.fn();
  const onSignedOut = vi.fn();
  const result = render(ErrorListDialog, { database: "my docs", api: { fetch: fetcher as typeof fetch, base: BASE, onSignedOut }, onclose });
  return { ...result, onclose, onSignedOut };
}
const answering = (errors: [string, string][]) => vi.fn(async () => new Response(listBytes(errors), { status: 200 }));

const dialog = () => screen.getByRole("dialog", { name: "Errors of the last Update: my docs" });
const rows = () => within(dialog()).queryAllByRole("treeitem");
const texts = () => rows().map((r) => r.textContent!.replace(/\s+/g, " ").trim());
const tree = () => within(dialog()).getByRole("tree");
const loaded = () => waitFor(() => expect(rows().length).toBeGreaterThan(0));

describe("the rows on screen of a long list", () => {
  const at = (rows: number, scrollTop: number) => rowWindow({ rows, rowH: 40, viewportH: 400, scrollTop, maxHeight: 1_000_000 });

  it("are those of the scroll position, a few more on each side", () => {
    const w = at(1000, 4000);
    expect(w.height).toBe(40_000);
    expect(w.first).toBeLessThanOrEqual(100);
    expect(w.last).toBeGreaterThanOrEqual(110);
    expect(w.last - w.first).toBeLessThan(30);
    expect(w.top).toBe(w.first * 40);
  });

  it("reach the last row when the list is higher than an element may be", () => {
    const w = at(200_000, 1_000_000 - 400);
    expect(w.height).toBe(1_000_000);
    expect(w.last).toBe(200_000);
    // the last row ends where the spacer does
    expect(w.top + (w.last - w.first) * 40).toBeCloseTo(1_000_000);
    expect(at(200_000, 0).first).toBe(0);
  });

  it("are scrolled into view by the position that shows a given row", () => {
    for (const rows of [1000, 200_000]) {
      const top = scrollTopOf(rows - 1, { rows, rowH: 40, viewportH: 400, maxHeight: 1_000_000 });
      expect(at(rows, top).last).toBe(rows);
      expect(scrollTopOf(0, { rows, rowH: 40, viewportH: 400, maxHeight: 1_000_000 })).toBe(0);
    }
  });
});

describe("a list higher than an element may be", () => {
  const size = (rows: number) => ({ rows, rowH: 40, viewportH: 400, maxHeight: 1_000_000 });

  it("stays where it was when a row opens or closes: the position is carried over to the new scale", () => {
    const before = size(100_000);
    const after = size(300_000);
    const offset = offsetAt(500_000, before);
    expect(offset).toBeGreaterThan(1_900_000);
    const scrollTop = scrollTopAt(offset, after);
    expect(offsetAt(scrollTop, after)).toBeCloseTo(offset, 3);
    // and into a list that fits, where a px of scrolling is a px of the list
    expect(scrollTopAt(8_000, size(1000))).toBe(8_000);
    // never past the end
    expect(scrollTopAt(1e9, size(1000))).toBe(1000 * 40 - 400);
  });

  it("is cut off lower on a dense or zoomed screen, where the browser's limit counts device pixels", () => {
    const height = () => rowWindow({ rows: 1_000_000, rowH: 40, viewportH: 400, scrollTop: 0 }).height;
    window.devicePixelRatio = 1;
    expect(height()).toBe(15_000_000);
    window.devicePixelRatio = 3;
    expect(height()).toBe(10_000_000);
  });
});

describe.skipIf(!built)("the Error list dialog", () => {
  beforeAll(async () => {
    const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
    wasm.initSync({ module: readFileSync(wasmFile) });
  });

  it("says Loading until the list is there, then shows its groups with the number of errors", async () => {
    const fetcher = answering(SOME);
    show(fetcher);
    expect(within(dialog()).getByText("Loading…")).toBeTruthy();
    await loaded();
    expect((fetcher.mock.calls[0] as unknown[])[0]).toBe(`${BASE}api/v1/admin/databases/my%20docs/errors`);
    expect(texts().map((t) => t.replace(/^[▸▾] ?/, ""))).toEqual(["Permission denied 2", "Input/output error 1"]);
    expect(within(dialog()).getByText("3 errors")).toBeTruthy();
    expect(within(dialog()).queryByText("Loading…")).toBeNull();
  });

  it("opens and closes a row with a click or the keyboard", async () => {
    show(answering(SOME));
    await loaded();
    const group = () => rows()[0]!;
    expect(group().getAttribute("aria-expanded")).toBe("false");
    await fireEvent.click(group());
    expect(group().getAttribute("aria-expanded")).toBe("true");
    expect(rows().length).toBeGreaterThan(2);
    await fireEvent.keyDown(tree(), { key: "Enter" });
    expect(group().getAttribute("aria-expanded")).toBe("false");
    await fireEvent.keyDown(tree(), { key: "ArrowRight" });
    expect(group().getAttribute("aria-expanded")).toBe("true");
    await fireEvent.keyDown(tree(), { key: "ArrowDown" });
    expect(tree().getAttribute("aria-activedescendant")).toBe(rows()[1]!.id);
    await fireEvent.keyDown(tree(), { key: "ArrowLeft" });
    await fireEvent.keyDown(tree(), { key: "ArrowLeft" });
    expect(group().getAttribute("aria-expanded")).toBe("false");
  });

  it("filters through the model, says when nothing matches, and copies what is left", async () => {
    const write = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: write } });
    show(answering(SOME));
    await loaded();
    const filter = within(dialog()).getByRole("searchbox", { name: "Filter" });
    await fireEvent.input(filter, { target: { value: "DEAD" } });
    await waitFor(() => expect(within(dialog()).getByText("1 error")).toBeTruthy());
    expect(texts()[0]).toContain("Input/output error");
    // its one accent button; the × stays neutral
    expect([...dialog().querySelectorAll("button.accent")].map((b) => b.textContent!.trim())).toEqual(["Copy all"]);
    await fireEvent.click(within(dialog()).getByRole("button", { name: "Copy all" }));
    await waitFor(() => expect(write).toHaveBeenCalledWith("/mnt/dead/x: Input/output error\n"));
    expect(toast.ok).toBe(true);

    await fireEvent.input(filter, { target: { value: "nowhere" } });
    await waitFor(() => expect(within(dialog()).getByText("No errors match")).toBeTruthy());
    expect(rows()).toEqual([]);
    expect((within(dialog()).getByRole("button", { name: "Copy all" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("filters by what was typed while it was still loading", async () => {
    let answer: (r: Response) => void = () => {};
    show(() => new Promise((resolve) => (answer = resolve)));
    await fireEvent.input(within(dialog()).getByRole("searchbox", { name: "Filter" }), { target: { value: "dead" } });
    answer(new Response(listBytes(SOME)));
    await waitFor(() => expect(within(dialog()).getByText("1 error")).toBeTruthy());
  });

  it("cuts a row's label at a backslash in a Windows path only", async () => {
    show(answering([["C:\\\\Users\\\\ann", "Denied"], ["/srv/odd\\\\name", "Denied"]]));
    await loaded();
    const pieces = () => [...dialog().querySelectorAll(".path")].map((p) => [...p.children].map((c) => c.textContent));
    await waitFor(() => expect(pieces()).toEqual([["/srv", "/odd\\name"], ["C:\\Users", "\\ann"]]));
  });

  it("has only the rows on screen in the page, and draws the next ones on scrolling", async () => {
    show(answering(MANY));
    await loaded();
    // the one group is open: its folder is the second row
    await fireEvent.click(rows()[1]!);
    expect(rows().length).toBeLessThan(60);
    expect(texts().some((t) => t.includes("file-00000"))).toBe(true);
    let scrollTop = 0;
    Object.defineProperty(tree(), "scrollTop", { configurable: true, get: () => scrollTop, set: (v) => (scrollTop = v) });
    scrollTop = 30 * 2500;
    await fireEvent.scroll(tree());
    expect(texts().some((t) => t.includes("file-02500"))).toBe(true);
    expect(texts().some((t) => t.includes("file-00000"))).toBe(false);
    expect(rows().length).toBeLessThan(60);
    await fireEvent.keyDown(tree(), { key: "End" });
    expect(texts().at(-1)).toContain("file-04999");
    await fireEvent.keyDown(tree(), { key: "Home" });
    expect(texts()[0]).toContain("Permission denied");
    // Left from deep inside goes back to the folder
    await fireEvent.keyDown(tree(), { key: "End" });
    await fireEvent.keyDown(tree(), { key: "ArrowLeft" });
    expect(tree().getAttribute("aria-activedescendant")).toBe(rows()[1]!.id);
  });

  it("brings the active row back into view before a key acts on it", async () => {
    show(answering(MANY));
    await loaded();
    await fireEvent.keyDown(tree(), { key: "ArrowDown" });
    let scrollTop = 0;
    Object.defineProperty(tree(), "scrollTop", { configurable: true, get: () => scrollTop, set: (v) => (scrollTop = v) });
    for (const [key, open] of [["Enter", "true"], [" ", "false"], ["ArrowRight", "true"], ["ArrowLeft", "false"]] as const) {
      scrollTop = 0;
      await fireEvent.scroll(tree());
      if (rows().length > 2) {
        scrollTop = 30 * 2500;
        await fireEvent.scroll(tree());
      }
      await fireEvent.keyDown(tree(), { key });
      expect(scrollTop, key).toBeLessThanOrEqual(30);
      expect(rows()[1]!.getAttribute("aria-expanded"), key).toBe(open);
    }
  });

  it.each([
    ["the list is gone", async () => new Response('{"code":"no_error_list"}', { status: 404 }), "no longer stored"],
    ["the Server fails", async () => new Response("", { status: 500 }), "could not be loaded"],
    ["the network fails", async () => Promise.reject(new TypeError("offline")), "could not be loaded"],
    ["the list is damaged", async () => new Response("not zstd", { status: 200 }), "could not be read"],
  ])("shows a message when %s", async (_what, fetcher, message) => {
    show(fetcher as () => Promise<Response>);
    await waitFor(() => expect(within(dialog()).getByRole("alert").textContent).toContain(message));
    expect(within(dialog()).queryByText("Loading…")).toBeNull();
    expect((within(dialog()).getByRole("button", { name: "Copy all" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("ends the session on a 401", async () => {
    const { onSignedOut } = show(async () => new Response("", { status: 401 }));
    await waitFor(() => expect(onSignedOut).toHaveBeenCalled());
  });

  it("closes on Escape, on its button and on the backdrop, and keeps Tab inside", async () => {
    const { onclose } = show(answering(SOME));
    await loaded();
    const close = within(dialog()).getByRole("button", { name: "Close" });
    await waitFor(() => expect(document.activeElement).toBe(close));
    tree().focus();
    await fireEvent.keyDown(tree(), { key: "Tab" });
    expect(document.activeElement).toBe(close);
    await fireEvent.keyDown(close, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(tree());
    await fireEvent.keyDown(document.body, { key: "Escape" });
    await fireEvent.click(close);
    const backdrop = dialog().parentElement!;
    await fireEvent.pointerDown(backdrop);
    await fireEvent.click(backdrop);
    expect(onclose).toHaveBeenCalledTimes(3);
  });

  it("takes a scroll that reaches it after it has closed", async () => {
    const open = show(answering(MANY));
    await loaded();
    const scroller = tree();
    const failed = vi.fn((e: ErrorEvent) => e.preventDefault());
    window.addEventListener("error", failed);
    open.unmount();
    await settle();
    scroller.dispatchEvent(new Event("scroll"));
    window.removeEventListener("error", failed);
    expect(failed).not.toHaveBeenCalled();
  });

  it("frees the model when it closes, also when it closes while loading", async () => {
    const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
    const free = vi.spyOn(wasm.ErrorListModel.prototype, "free");
    const open = show(answering(SOME));
    await loaded();
    open.unmount();
    expect(free).toHaveBeenCalledTimes(1);

    let answer: (r: Response) => void = () => {};
    let signal: AbortSignal | null | undefined;
    const early = show((_url, init) => {
      signal = init?.signal;
      return new Promise((resolve) => (answer = resolve));
    });
    early.unmount();
    expect(signal?.aborted).toBe(true);
    const response = new Response(listBytes(SOME));
    const read = vi.spyOn(response, "arrayBuffer");
    answer(response);
    await waitFor(() => expect(read).toHaveBeenCalled());
    await settle();
    expect(made.length).toBe(1);
    expect(free).toHaveBeenCalledTimes(made.length);
  });

  it("makes no model when it closes after the list arrived", async () => {
    // the frame the dialog waits for before it reads the list: held back
    let frame: FrameRequestCallback | undefined;
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => ((frame = callback), 1));
    const open = show(answering(SOME));
    await waitFor(() => expect(frame).toBeDefined());
    open.unmount();
    frame!(0);
    await settle();
    expect(made.length).toBe(0);
  });

  it("makes no model when it closes while the module loads", async () => {
    const abort = new AbortController();
    const model = createErrorListModel(() => listBytes(SOME), abort.signal);
    abort.abort();
    expect(await model).toBeNull();
    expect(made.length).toBe(0);
  });

  it("speaks German", async () => {
    setLanguage("de");
    show(answering(SOME));
    const german = screen.getByRole("dialog", { name: "Fehler der letzten Aktualisierung: my docs" });
    expect(within(german).getByText("Wird geladen…")).toBeTruthy();
    await waitFor(() => expect(within(german).getByText("3 Fehler")).toBeTruthy());
    expect(within(german).getByRole("button", { name: "Alle kopieren" })).toBeTruthy();
    expect(within(german).getByRole("searchbox", { name: "Filtern" })).toBeTruthy();
  });

  it("writes the counts of its rows as German does", async () => {
    setLanguage("de");
    show(answering(MANY));
    await waitFor(() => expect(screen.queryAllByRole("treeitem").length).toBeGreaterThan(0));
    expect(screen.getAllByRole("treeitem")[0]!.querySelector(".count")!.textContent).toBe("5.000");
  });
});

describe.skipIf(!built)("Show all… in the Update history", () => {
  const record = { state: "succeeded", started: 1, finished: 2, duration_ms: 1000, trigger: "manual", entries: 5, error_count: 3, errors: [{ path: "/srv/docs/a", message: "Permission denied" }] };

  async function openHistory(records: unknown[]) {
    const opened = await openSettings({
      admin: true,
      category: "Server",
      route: (r) => {
        if (r.path === "api/v1/users") return json([]);
        if (r.path === "api/v1/admin/databases") return json([{ name: "docs", state: "idle", managed: false, entries: 5, roots: [{ scan_path: "/srv/docs" }] }]);
        if (r.path === "api/v1/admin/databases/docs/updates") return json(records);
        if (r.path === "api/v1/admin/exclude") return json({ patterns: [], managed_by: null });
        return undefined;
      },
    });
    const history = screen.getByRole("region", { name: "Update history" });
    const disclosure = within(history).getByText(/Update history \(/).closest("details")!;
    disclosure.open = true;
    await fireEvent(disclosure, new Event("toggle"));
    await waitFor(() => expect(within(history).getByRole("list", { name: "Updates of docs" })).toBeTruthy());
    await settle();
    return { ...opened, list: within(history).getByRole("list", { name: "Updates of docs" }) };
  }

  it("leaves the keys to the close question over it, and takes them again after Keep editing", async () => {
    const { host, list } = await openHistory([{ ...record, error_list: true }]);
    await fireEvent.click(within(list).getByRole("button", { name: "Show all…" }));
    await settle();
    const errors = () => screen.queryByRole("dialog", { name: "Errors of the last Update: docs" });
    const close = within(errors()!).getByRole("button", { name: "Close" });
    close.focus();
    // as the browser's Back asks: something is pending and the window is asked to close
    host.send({ HistoryLimitEdited: "77" });
    host.send("CloseRequested");
    await settle();
    const question = () => screen.queryByRole("alertdialog");
    const [keep, , save] = within(question()!).getAllByRole("button");
    expect(document.activeElement).toBe(keep);
    await fireEvent.keyDown(keep!, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(save);
    await fireEvent.keyDown(save!, { key: "Escape" });
    await settle();
    expect(question()).toBeNull();
    expect(document.activeElement).toBe(close);
    await fireEvent.keyDown(close, { key: "Tab", shiftKey: true });
    expect(errors()!.contains(document.activeElement)).toBe(true);
    expect(document.activeElement).not.toBe(close);
    await fireEvent.keyDown(close, { key: "Escape" });
    await settle();
    expect(errors()).toBeNull();
  });

  it("is on the record whose Error list is stored, and no other", async () => {
    const { list } = await openHistory([{ ...record, error_list: true }, record]);
    const [marked, older] = [...list.children] as HTMLElement[];
    expect(within(marked!).getByRole("button", { name: "Show all…" })).toBeTruthy();
    expect(within(older!).queryByRole("button", { name: "Show all…" })).toBeNull();
  });

  it("is nowhere when no record has the list", async () => {
    await openHistory([record]);
    expect(screen.queryByRole("button", { name: "Show all…" })).toBeNull();
  });

  it("opens the dialog over Settings; Escape closes only the dialog and gives the focus back", async () => {
    const { list, back, requests } = await openHistory([{ ...record, error_list: true }]);
    const link = within(list).getByRole("button", { name: "Show all…" });
    link.focus();
    await fireEvent.click(link);
    const name = "Errors of the last Update: docs";
    expect(screen.getByRole("dialog", { name })).toBeTruthy();
    await waitFor(() => expect(requests.some((r) => r.path === "api/v1/admin/databases/docs/errors")).toBe(true));
    await settle();
    await fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name })).toBeNull());
    expect(back).not.toHaveBeenCalled();
    expect(screen.getByRole("dialog", { name: "Settings" })).toBeTruthy();
    expect(document.activeElement).toBe(link);
  });
});
