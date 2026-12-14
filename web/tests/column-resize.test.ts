import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Results from "../src/components/Results.svelte";
import { LocalState } from "../src/lib/storage";
import type { Column, Row, ViewState } from "../src/lib/types";

const AUTO = "minmax(96px, 4fr) minmax(72px, 5fr) minmax(64px, 88px) minmax(72px, 1.6fr)"; // the window is narrower than 900 px

function row(name: string): Row {
  return {
    display: { size: "1 KiB", ext: "", type: "", flags: "" },
    source: "media",
    hit: { database: "media", path: `/x/${name}`, name, type: "file", flags: {}, size: 1024, folder_size: null, entry_count: null, mtime: 1_700_000_000, btime: null, name_match_ranges: [], path_match_ranges: [], matched_via_folded_name: false, folded_name: null, rank_class: "prefix" },
    path: "/x",
    source_kind: "Server",
    remapped: false,
    path_ranges: [],
    source_name: "Media",
    has_web_link: false,
    content_allowed: true,
    selected: false,
  } as unknown as Row;
}

function view(columns: Column[] = ["name", "path", "size", "modified"], source = false): ViewState {
  const rows = [row("a.txt"), row("b.txt")];
  return {
    view_mode: "details",
    columns,
    show_source_column: source,
    sort: "ranked",
    rows,
    rows_start: 0,
    row_count: rows.length,
    scroll_top: 0,
    searches_begun: 0,
    new_above: 0,
    notice: null,
    context_menu: [],
    context_menu_open: false,
    focused_row: null,
    focused_hit: null,
    thumbnail_size: null,
    phone: false,
  } as unknown as ViewState;
}

function memory() {
  const map = new Map<string, string>();
  return { map, getItem: (k: string) => map.get(k) ?? null, setItem: (k: string, v: string) => void map.set(k, v), removeItem: (k: string) => void map.delete(k) };
}

const header = () => document.querySelector<HTMLElement>(".details-header")!;
const firstRow = () => document.querySelector<HTMLElement>(".scroller .row")!;
const grip = (name: string) => document.querySelector<HTMLElement>(`.column-grip[title="Resize column ${name}"]`)!;
const tracks = (el: HTMLElement) => el.style.gridTemplateColumns.split(" ").map(parseFloat);

// jsdom has no layout: the list is 800 px wide, the header's buttons 160, and every header cell is 150 px wide.
beforeEach(() => {
  vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(800);
  // the list has a 15 px scrollbar
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockImplementation(function (this: HTMLElement) {
    return this.classList.contains("scroller") ? 815 : 160;
  });
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({ width: 150, height: 30, x: 0, y: 0, top: 0, left: 0, right: 150, bottom: 30, toJSON: () => ({}) });
});
afterEach(async () => {
  cleanup();
  await tick();
  vi.restoreAllMocks();
});

async function drag(name: string, from: number, to: number, id = 1) {
  const g = grip(name);
  await fireEvent.pointerDown(g, { pointerId: id, button: 0, clientX: from, pointerType: "mouse" });
  await fireEvent.pointerMove(g, { pointerId: id, clientX: to, buttons: 1 });
  await fireEvent.pointerUp(g, { pointerId: id, clientX: to });
}

describe("resizing the Details columns", () => {
  it("leaves the automatic layout alone while nothing is dragged", () => {
    render(Results, { view: view(), send: () => {}, base: "https://h.example/" });
    expect(header().style.gridTemplateColumns).toBe(AUTO);
    expect(firstRow().style.gridTemplateColumns).toBe(AUTO);
  });

  it("has a grip at the right edge of every header, Source included, outside the sorting button", () => {
    render(Results, { view: view(["name", "path", "size", "modified", "ext"], true), send: () => {}, base: "https://h.example/" });
    expect(document.querySelectorAll(".column-grip").length).toBe(6);
    for (const g of document.querySelectorAll(".column-grip")) expect(g.closest("button")).toBeNull();
    // every header is still one grid item of its own
    expect(header().querySelectorAll(":scope > [role=columnheader]").length).toBe(6);
  });

  it("a drag sets the column's width from its real width, in the header and the rows alike", async () => {
    render(Results, { view: view(), send: () => {}, base: "https://h.example/" });
    await drag("Size", 100, 160); // 150 px at the start, 60 more
    const widths = tracks(header());
    expect(widths[2]).toBe(210);
    expect(header().style.gridTemplateColumns).toBe(firstRow().style.gridTemplateColumns);
    expect(header().style.gridTemplateColumns).toMatch(/^[\d.]+px [\d.]+px 210px [\d.]+px$/);
  });

  it("never drags a column below its minimum", async () => {
    render(Results, { view: view(), send: () => {}, base: "https://h.example/" });
    await drag("Size", 500, 0);
    expect(tracks(header())[2]).toBe(40);
  });

  it("a double-click gives the column back its automatic width", async () => {
    const local = new LocalState(memory(), "/");
    render(Results, { view: view(), send: () => {}, base: "https://h.example/", local });
    await drag("Size", 100, 160);
    await fireEvent.dblClick(grip("Size"));
    expect(header().style.gridTemplateColumns).toBe(AUTO);
    expect(local.columnWidths()).toEqual({});
  });

  it("neither a drag nor a click on a grip sorts", async () => {
    const send = vi.fn();
    render(Results, { view: view(), send, base: "https://h.example/" });
    await drag("Size", 100, 160);
    await fireEvent.click(grip("Size"));
    await fireEvent.click(grip("Name"));
    expect(send).not.toHaveBeenCalledWith(expect.objectContaining({ ColumnClicked: expect.anything() }));
    await fireEvent.click(screen.getByRole("button", { name: "Size" }));
    expect(send).toHaveBeenCalledWith({ ColumnClicked: "size" });
  });

  it("stores the width at the end of the drag, not on each move", async () => {
    const store = memory();
    const local = new LocalState(store, "/");
    render(Results, { view: view(), send: () => {}, base: "https://h.example/", local });
    const g = grip("Size");
    await fireEvent.pointerDown(g, { pointerId: 1, button: 0, clientX: 100 });
    await fireEvent.pointerMove(g, { pointerId: 1, clientX: 130, buttons: 1 });
    await fireEvent.pointerMove(g, { pointerId: 1, clientX: 160, buttons: 1 });
    expect(store.map.size).toBe(0);
    await fireEvent.pointerUp(g, { pointerId: 1, clientX: 160 });
    expect(local.columnWidths()).toEqual({ size: 210 });
  });

  it("a click on a grip without a move stores nothing and changes nothing", async () => {
    const store = memory();
    render(Results, { view: view(), send: () => {}, base: "https://h.example/", local: new LocalState(store, "/") });
    await drag("Size", 100, 100);
    expect(store.map.size).toBe(0);
    expect(header().style.gridTemplateColumns).toBe(AUTO);
  });

  it("pointercancel ends the drag: later moves change nothing", async () => {
    const local = new LocalState(memory(), "/");
    render(Results, { view: view(), send: () => {}, base: "https://h.example/", local });
    const g = grip("Size");
    await fireEvent.pointerDown(g, { pointerId: 1, button: 0, clientX: 100 });
    await fireEvent.pointerMove(g, { pointerId: 1, clientX: 130, buttons: 1 });
    await fireEvent.pointerCancel(g, { pointerId: 1 });
    await fireEvent.pointerMove(g, { pointerId: 1, clientX: 300, buttons: 1 });
    expect(tracks(header())[2]).toBe(180);
    expect(local.columnWidths()).toEqual({ size: 180 });
  });

  it("only the primary button drags", async () => {
    render(Results, { view: view(), send: () => {}, base: "https://h.example/" });
    const g = grip("Size");
    await fireEvent.pointerDown(g, { pointerId: 1, button: 2, clientX: 100 });
    await fireEvent.pointerMove(g, { pointerId: 1, clientX: 160, buttons: 1 });
    expect(header().style.gridTemplateColumns).toBe(AUTO);
  });

  it("widths survive a reload, and broken stored data is ignored", async () => {
    const store = memory();
    render(Results, { view: view(), send: () => {}, base: "https://h.example/", local: new LocalState(store, "/") });
    await drag("Size", 100, 160);
    cleanup();
    render(Results, { view: view(), send: () => {}, base: "https://h.example/", local: new LocalState(store, "/") });
    expect(tracks(header())[2]).toBe(210);
    expect(tracks(firstRow())[2]).toBe(210);
    cleanup();

    store.map.set("locate64:/:column-widths", JSON.stringify({ size: "wide", name: -5, path: 0, modified: null }));
    render(Results, { view: view(), send: () => {}, base: "https://h.example/", local: new LocalState(store, "/") });
    expect(header().style.gridTemplateColumns).toBe(AUTO);
  });

  it("a stored width of a column that is not shown does not change the layout", () => {
    const store = memory();
    store.map.set("locate64:/:column-widths", JSON.stringify({ ext: 300 }));
    render(Results, { view: view(), send: () => {}, base: "https://h.example/", local: new LocalState(store, "/") });
    expect(header().style.gridTemplateColumns).toBe(AUTO);
  });

  it("the Source column and the optional columns each have their own width", async () => {
    render(Results, { view: view(["name", "path", "size", "ext"], true), send: () => {}, base: "https://h.example/" });
    await drag("Source", 0, -10);
    await drag("Ext", 0, 10);
    const widths = tracks(header());
    expect(widths.length).toBe(5);
    expect(widths.slice(2)).toEqual([88, 160, 140]);
    expect(tracks(firstRow())).toEqual(widths);
  });

  it("takes the pointer: setPointerCapture gets the pointer's id", async () => {
    const capture = vi.fn();
    (HTMLElement.prototype as any).setPointerCapture = capture;
    try {
      render(Results, { view: view(), send: () => {}, base: "https://h.example/" });
      await fireEvent.pointerDown(grip("Size"), { pointerId: 7, button: 0, clientX: 100 });
      expect(capture).toHaveBeenCalledWith(7);
    } finally {
      delete (HTMLElement.prototype as any).setPointerCapture;
    }
  });

  it("a second pointer does not join or end the drag", async () => {
    render(Results, { view: view(), send: () => {}, base: "https://h.example/" });
    const g = grip("Size");
    await fireEvent.pointerDown(g, { pointerId: 1, button: 0, clientX: 100 });
    await fireEvent.pointerDown(grip("Ext") ?? grip("Path"), { pointerId: 2, button: 0, clientX: 0 });
    await fireEvent.pointerMove(g, { pointerId: 2, clientX: 300, buttons: 1 });
    await fireEvent.pointerUp(g, { pointerId: 2 });
    expect(header().style.gridTemplateColumns).toBe(AUTO);
    await fireEvent.pointerMove(g, { pointerId: 1, clientX: 130, buttons: 1 });
    expect(tracks(header())[2]).toBe(180);
  });

  it("a move with no button down ends the drag", async () => {
    const local = new LocalState(memory(), "/");
    render(Results, { view: view(), send: () => {}, base: "https://h.example/", local });
    const g = grip("Size");
    await fireEvent.pointerDown(g, { pointerId: 1, button: 0, clientX: 100 });
    await fireEvent.pointerMove(g, { pointerId: 1, clientX: 130, buttons: 1 });
    await fireEvent.pointerMove(g, { pointerId: 1, clientX: 200, buttons: 0 });
    expect(tracks(header())[2]).toBe(180);
    expect(local.columnWidths()).toEqual({ size: 180 });
    await fireEvent.pointerMove(g, { pointerId: 1, clientX: 250, buttons: 1 });
    expect(tracks(header())[2]).toBe(180);
  });

  it("a drag whose grips go away (another view mode) ends there and saves; later moves change nothing and a new drag works", async () => {
    const local = new LocalState(memory(), "/");
    const { rerender } = render(Results, { view: view(), send: () => {}, base: "https://h.example/", local });
    const g = grip("Size");
    await fireEvent.pointerDown(g, { pointerId: 1, button: 0, clientX: 100 });
    await fireEvent.pointerMove(g, { pointerId: 1, clientX: 130, buttons: 1 });
    await rerender({ view: { ...view(), view_mode: "list" } });
    expect(local.columnWidths()).toEqual({ size: 180 });
    await rerender({ view: view() });
    await fireEvent.pointerMove(grip("Size"), { pointerId: 1, clientX: 400, buttons: 1 });
    expect(tracks(header())[2]).toBe(180);
    await drag("Size", 100, 110, 2);
    expect(tracks(header())[2]).toBe(160);
  });

  it("a drag of the Source column ends when the column goes, and when the page goes", async () => {
    const local = new LocalState(memory(), "/");
    const { rerender, unmount } = render(Results, { view: view(["name", "path", "size", "modified"], true), send: () => {}, base: "https://h.example/", local });
    await fireEvent.pointerDown(grip("Source"), { pointerId: 1, button: 0, clientX: 100 });
    await fireEvent.pointerMove(grip("Source"), { pointerId: 1, clientX: 90, buttons: 1 });
    await rerender({ view: view() });
    expect(local.columnWidths()).toEqual({ source: 140 });
    await drag("Size", 100, 110, 2);
    await fireEvent.pointerDown(grip("Size"), { pointerId: 3, button: 0, clientX: 100 });
    await fireEvent.pointerMove(grip("Size"), { pointerId: 3, clientX: 110, buttons: 1 });
    unmount();
    expect(local.columnWidths()).toEqual({ source: 140, size: 160 });
  });

  it("a column added or removed after a drag keeps the dragged widths and gives the new one its automatic width", async () => {
    const { rerender } = render(Results, { view: view(), send: () => {}, base: "https://h.example/" });
    await drag("Size", 100, 160);
    await rerender({ view: view(["name", "path", "size", "modified", "ext"]) });
    const added = tracks(header());
    expect(added.length).toBe(5);
    expect(added[2]).toBe(210);
    expect(added[4]).toBeGreaterThanOrEqual(40);
    expect(tracks(firstRow())).toEqual(added);
    await rerender({ view: view(["name", "path", "modified"]) });
    expect(header().style.gridTemplateColumns).toBe("minmax(96px, 4fr) minmax(72px, 5fr) minmax(72px, 1.6fr)"); // nothing shown is dragged
    await rerender({ view: view(["name", "path", "size", "modified"]) });
    expect(tracks(header())[2]).toBe(210);
  });

  it("header and rows have the same tracks, automatic or dragged, with the scrollbar's room added to the header's padding", async () => {
    render(Results, { view: view(), send: () => {}, base: "https://h.example/" });
    expect(header().style.paddingRight).toBe("191px");
    expect(header().style.getPropertyValue("--gutter")).toBe("15px");
    expect(firstRow().style.paddingRight).toBe("176px");
    expect(header().style.gridTemplateColumns).toBe(firstRow().style.gridTemplateColumns);
    await drag("Size", 100, 160);
    expect(header().style.gridTemplateColumns).toBe(firstRow().style.gridTemplateColumns);
  });

  it("the header cells are named by their text alone and tell the sort order", () => {
    render(Results, { view: { ...view(), sort: { key: "size", direction: "asc" } } as ViewState, send: () => {}, base: "https://h.example/" });
    expect(screen.getByRole("columnheader", { name: "Size ▲" }).getAttribute("aria-sort")).toBe("ascending");
  });
});

describe("the focused Hit stays in view", () => {
  function tall(focused: number | null, scroll_top = 0): ViewState {
    const rows = Array.from({ length: 100 }, (_, i) => row(`f${i}.txt`));
    const v = view();
    return { ...v, rows, row_count: rows.length, scroll_top, focused_row: focused, focused_hit: focused === null ? null : (rows[focused].hit as unknown as ViewState["focused_hit"]) } as ViewState;
  }
  const scroller = () => document.querySelector<HTMLElement>(".scroller")!;

  it("a key that moves the focus below the rows in view scrolls the row into view, and only then", async () => {
    vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(300);
    const { rerender } = render(Results, { view: tall(0), send: () => {}, base: "https://h.example/" });
    await tick();
    scroller().scrollTop = 0;
    await rerender({ view: tall(50), send: () => {}, base: "https://h.example/" });
    await tick();
    // the row ends at (50 + 1) * 30 px; the list is 300 px high
    expect(scroller().scrollTop).toBe(51 * 30 - 300);
    // the User scrolls by wheel; a later render with the same focused Hit leaves it where it is
    scroller().scrollTop = 900;
    await rerender({ view: tall(50), send: () => {}, base: "https://h.example/" });
    await tick();
    expect(scroller().scrollTop).toBe(900);
  });

  it("a row above the rows in view comes to the top", async () => {
    vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(300);
    const { rerender } = render(Results, { view: tall(50, 40), send: () => {}, base: "https://h.example/" });
    await tick();
    scroller().scrollTop = 1200;
    await rerender({ view: tall(3, 40), send: () => {}, base: "https://h.example/" });
    await tick();
    expect(scroller().scrollTop).toBe(3 * 30);
  });

  it("focus moving between the fields, with the same Hit, scrolls nothing", async () => {
    vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(300);
    const { rerender } = render(Results, { view: tall(0), send: () => {}, base: "https://h.example/" });
    await tick();
    scroller().scrollTop = 600;
    await rerender({ view: { ...tall(0), focus: "Query" } as unknown as ViewState, send: () => {}, base: "https://h.example/" });
    await tick();
    expect(scroller().scrollTop).toBe(600);
  });
});
