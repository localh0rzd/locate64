import { describe, expect, it } from "vitest";
import { HISTORY_LIMIT, LocalState } from "../src/lib/storage";
import type { SavedSearch, ViewSettings } from "../src/lib/types";

function memory() {
  const map = new Map<string, string>();
  return {
    map,
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => void map.set(k, v),
  };
}

const settings: ViewSettings = {
  view: "thumbnails",
  optional_columns: ["ext"],
  sort: { key: "size", direction: "desc" },
  preview_open: true,
  preview_width: 400,
  thumbnail_size: 96,
};

describe("LocalState", () => {
  it("round-trips view settings in the wire shape, per Database", () => {
    const state = new LocalState(memory(), "/");
    state.saveViewSettings("photos", settings);
    expect(state.viewSettings("photos")).toEqual(settings);
    expect(state.viewSettings("code")).toBeNull();
  });

  it("stores view settings as the wire JSON, lowercase names", () => {
    const store = memory();
    new LocalState(store, "/").saveViewSettings("photos", settings);
    const [text] = [...store.map.values()];
    expect(JSON.parse(text!)).toMatchObject({ view: "thumbnails", sort: { key: "size", direction: "desc" } });
  });

  it("skips stored Saved searches that are not well formed and counts them", () => {
    const store = memory();
    const state = new LocalState(store, "/");
    const good = { name: "Pics", store: "Local", query: "ext:jpg", view_settings: settings, id: null };
    store.setItem("locate64:/:saved-searches", JSON.stringify([good, null, { name: "" }, { name: "x", query: 5 }, { name: "y", query: "q", view_settings: "oops" }, "text", { name: "ok", query: "q" }]));
    const { searches, skipped } = state.localSavedSearches();
    expect(searches.map((s) => s.name)).toEqual(["Pics", "ok"]);
    expect(skipped).toBe(5);
  });

  it("ignores stored view settings that are not an object", () => {
    const store = memory();
    store.setItem("locate64:/:view:photos", "[1,2]");
    store.setItem("locate64:/:view:code", "\"text\"");
    const state = new LocalState(store, "/");
    expect(state.viewSettings("photos")).toBeNull();
    expect(state.viewSettings("code")).toBeNull();
  });

  it("keeps two base paths apart", () => {
    const store = memory();
    new LocalState(store, "/a/").saveViewSettings("x", settings);
    expect(new LocalState(store, "/b/").viewSettings("x")).toBeNull();
  });

  it("ignores corrupt stored text", () => {
    const store = memory();
    const state = new LocalState(store, "/");
    store.map.set("locate64:/:history", "{not json");
    expect(state.history()).toEqual([]);
    expect(state.viewSettings("x")).toBeNull();
  });

  it("moves a repeated Query to the end of History and caps it", () => {
    const state = new LocalState(memory(), "/");
    state.appendHistory("a");
    state.appendHistory("b");
    state.appendHistory("a");
    expect(state.history()).toEqual(["b", "a"]);
    for (let i = 0; i < HISTORY_LIMIT + 5; i++) state.appendHistory(`q${i}`);
    expect(state.history()).toHaveLength(HISTORY_LIMIT);
    expect(state.history().at(-1)).toBe(`q${HISTORY_LIMIT + 4}`);
  });

  it("replaces a local Saved search of the same name", () => {
    const state = new LocalState(memory(), "/");
    const search: SavedSearch = { name: "Pics", store: "Local", query: "ext:jpg", view_settings: settings, id: null };
    state.saveLocalSearch(search);
    state.saveLocalSearch({ ...search, query: "ext:png" });
    expect(state.localSavedSearches()).toEqual({ searches: [{ ...search, query: "ext:png" }], skipped: 0 });
  });
});
