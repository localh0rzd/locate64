import { describe, expect, it } from "vitest";
import { LocalState } from "../src/lib/storage";
import type { SavedSearch, ViewSettings } from "../src/lib/types";

function memory() {
  const map = new Map<string, string>();
  return {
    map,
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => void map.set(k, v),
    removeItem: (k: string) => void map.delete(k),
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

  it("keeps the whole History as the model says it, most recent first", () => {
    const state = new LocalState(memory(), "/");
    state.saveHistory(["b", "a"]);
    expect(state.history()).toEqual(["b", "a"]);
    state.saveHistory([]);
    expect(state.history()).toEqual([]);
  });

  it("replaces a local Saved search of the same name", () => {
    const state = new LocalState(memory(), "/");
    const search: SavedSearch = { name: "Pics", store: "Local", query: "ext:jpg", view_settings: settings, id: null };
    state.saveLocalSearch(search);
    state.saveLocalSearch({ ...search, query: "ext:png" });
    expect(state.localSavedSearches()).toEqual({ searches: [{ ...search, query: "ext:png" }], skipped: 0 });
  });

  it("reads preferences with defaults for what is missing or not valid", () => {
    const store = memory();
    const state = new LocalState(store, "/");
    expect(state.preferences()).toEqual({ theme: "System", language: null, history_limit: null });
    store.setItem("locate64:/:preferences", JSON.stringify({ theme: "Blue", history_limit: -3 }));
    expect(state.preferences()).toEqual({ theme: "System", language: null, history_limit: null });
    state.savePreferences({ theme: "Dark", language: "de", history_limit: 0 });
    expect(state.preferences()).toEqual({ theme: "Dark", language: "de", history_limit: 0 });
    // "follow the browser" removes the chosen language
    state.savePreferences({ theme: "Dark", language: null, history_limit: 0 });
    expect(state.language()).toBeNull();
  });

  it("clears History", () => {
    const state = new LocalState(memory(), "/");
    state.saveHistory(["a"]);
    state.clearHistory();
    expect(state.history()).toEqual([]);
  });

  it("keeps Remap rules per Server and skips entries that are not rules", () => {
    const store = memory();
    const state = new LocalState(store, "/");
    state.saveRemapRules("https://h", [{ from: "/a", to: "/b" }]);
    expect(state.remapRules("https://h")).toEqual([{ from: "/a", to: "/b" }]);
    expect(state.remapRules("https://other")).toEqual([]);
    store.setItem("locate64:/:remap:https://h", JSON.stringify([{ from: "/a", to: "/b" }, 3, { from: "/x" }]));
    expect(state.remapRules("https://h")).toEqual([{ from: "/a", to: "/b" }]);
  });

  it("keeps the Guest's History and local Saved searches apart from a signed-in User's, in both directions", () => {
    const store = memory();
    const user = new LocalState(store, "/");
    user.saveHistory(["user query"]);
    user.saveLocalSearch({ name: "mine", query: "a", view_settings: undefined, store: "Local", id: null } as unknown as SavedSearch);
    user.savePreferences({ theme: "Dark", language: "de", history_limit: 7 });
    user.saveRemapRules("https://h", [{ from: "/a", to: "/b" }]);

    const guest = new LocalState(store, "/", "guest");
    expect(guest.history()).toEqual([]);
    expect(guest.localSavedSearches().searches).toEqual([]);
    guest.saveHistory(["guest query"]);
    guest.saveLocalSearch({ name: "public", query: "b", view_settings: undefined, store: "Local", id: null } as unknown as SavedSearch);
    expect(guest.history()).toEqual(["guest query"]);
    expect(guest.localSavedSearches().searches.map((s) => s.name)).toEqual(["public"]);

    // the User's own keys are the ones they always had, and do not show the Guest's
    expect(store.map.has("locate64:/:history")).toBe(true);
    expect(user.history()).toEqual(["user query"]);
    expect(user.localSavedSearches().searches.map((s) => s.name)).toEqual(["mine"]);

    // theme, language and Remap rules are one set for both
    expect(guest.preferences()).toEqual(user.preferences());
    expect(guest.remapRules("https://h")).toEqual([{ from: "/a", to: "/b" }]);

    // clearing the Guest's History leaves the User's
    guest.clearHistory();
    expect(guest.history()).toEqual([]);
    expect(user.history()).toEqual(["user query"]);
  });

  it("remembers the dragged column widths per base path, and ignores what cannot be a width", () => {
    const store = memory();
    const state = new LocalState(store, "/a/");
    expect(state.columnWidths()).toEqual({});
    state.saveColumnWidths({ name: 300, source: 120.5 });
    expect(new LocalState(store, "/a/").columnWidths()).toEqual({ name: 300, source: 120.5 });
    expect(new LocalState(store, "/b/").columnWidths()).toEqual({});

    store.map.set("locate64:/a/:column-widths", JSON.stringify({ name: -3, path: "wide", size: 90 }));
    expect(state.columnWidths()).toEqual({ size: 90 });
    store.map.set("locate64:/a/:column-widths", "{not json");
    expect(state.columnWidths()).toEqual({});
  });
});
