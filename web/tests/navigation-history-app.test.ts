import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { PHONE_QUERY } from "../src/lib/platform";
import { Host } from "../src/lib/host";
import { SettingsHost } from "../src/lib/settings-host";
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
  static last: FakeEventSource | null = null;
  readyState = 1;
  private listeners = new Map<string, (event: { data: string }) => void>();
  constructor(public url: string) {
    FakeEventSource.last = this;
  }
  addEventListener(name: string, listener: (event: { data: string }) => void) {
    this.listeners.set(name, listener);
  }
  emit(name: string) {
    this.listeners.get(name)?.({ data: "{}" });
  }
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
/** The hash writer's quiet time is 300 ms: the address is waited for, not slept on. */
const hashIs = (hash: string) => waitFor(() => expect(location.hash).toBe(hash), { timeout: 2000 });
const hashHas = (part: string) => waitFor(() => expect(location.hash).toContain(part), { timeout: 2000 });
const popped = () => new Promise<void>((r) => window.addEventListener("popstate", () => r(), { once: true }));
const goBack = async () => {
  const arrived = popped();
  history.back();
  await arrived;
  await new Promise((r) => setTimeout(r, 0)); // the App's own handler has run
};

describe.skipIf(!existsSync(wasmFile))("Back and Forward through the Navigation history", () => {
  /** `links` answers a store of the User's own Web links (it may hang). */
  const server = (state: { user: object | null; held?: Promise<unknown> } = { user: { username: "u", is_admin: false } }, links: () => Promise<Response> = async () => new Response("{}", { status: 200 })) => {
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
      if (path.endsWith("api/v1/user")) await state.held;
      if (path.endsWith("api/v1/user")) return state.user ? new Response(JSON.stringify(state.user), { status: 200 }) : new Response("{}", { status: 401 });
      if (path.endsWith("api/v1/databases")) return new Response(JSON.stringify([{ name: "media" }, { name: "docs" }]), { status: 200 });
      if (path.endsWith("api/v1/search")) {
        searches.push(JSON.parse(init!.body as string));
        const hits = [hit("media", "/pics/a.jpg"), hit("media", "/pics/b.jpg")];
        return new Response(JSON.stringify({ hits, total: hits.length, capped: false }), { status: 200 });
      }
      if (path.endsWith("api/v1/web-links/own")) return links();
      if (path.endsWith("api/v1/web-links")) return new Response(JSON.stringify({ admin: [], own: [] }), { status: 200 });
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
    await hashIs("#q=cat");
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
    await hashHas("hit=media:/pics/a.jpg");
    expect(location.hash).toContain("hit=media:/pics/a.jpg");
    await goBack();
    await waitFor(() => expect(startPanel()).not.toBeNull());
    history.forward();
    await waitFor(() => expect(queryField().value).toBe("jpg"));
    await waitFor(() => expect(document.querySelector(".scroller [role=option]")!.getAttribute("aria-selected")).toBe("true"));
    expect(searches.at(-1).query).toBe("jpg");
    await hashHas("hit=media:/pics/a.jpg");
    expect(location.hash).toContain("hit=media:/pics/a.jpg");
  });

  it("opens the Viewer with a push, closes it on Back without a new search, and goes back on its close button", async () => {
    const searches = server();
    const push = vi.spyOn(history, "pushState");
    await open();
    await type("jpg");
    const row = await focusFirstHit();
    await hashHas("hit=media:/pics/a.jpg");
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
    await waitFor(() => expect(history.state?.depth).toBe(1)); // the close's own Back has landed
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
    await hashIs("#q=cat");
    await type("");
    await waitFor(() => expect(startPanel()).not.toBeNull());
    expect(back).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(history.state?.depth).toBe(0));
    await hashIs("");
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
    await hashIs("");
    expect(back).not.toHaveBeenCalled();
    expect(push).not.toHaveBeenCalled();
    expect(location.hash).toBe("");
  });

  it("shows the Query in the field after Back and Forward, also when the field was left", async () => {
    server();
    await open();
    queryField().focus();
    await type("photo");
    await hashIs("#q=photo");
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
    await hashIs("#q=jpg");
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
    await hashHas("hit=media:/pics/a.jpg");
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

  it("clears the address of an entry a window wrote when the page loads signed out, and keeps one that records no principal", async () => {
    history.replaceState({ depth: 1, principal: { viewer: "user", username: "alice" }, below: 0 }, "", "/#q=secret");
    server({ user: null });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await screen.findByLabelText("Username");
    expect(location.hash).toBe("");
    expect(history.state?.principal).toBeUndefined();
    cleanup();
    history.replaceState({}, "", "/#q=typed");
    render(App);
    await screen.findByLabelText("Username");
    expect(location.hash).toBe("#q=typed");
  });

  it("keeps the Hit switched to just before the Viewer is closed in the entry left behind", async () => {
    server();
    await open();
    await type("jpg");
    const row = await focusFirstHit();
    await fireEvent.keyDown(row, { key: "Enter" });
    await waitFor(() => expect(viewer()).not.toBeNull());
    await fireEvent.click(screen.getByRole("button", { name: "Next" }));
    // both Databases hold the two pictures: a.jpg twice, then b.jpg
    await fireEvent.click(screen.getByRole("button", { name: "Next" }));
    await fireEvent.click(screen.getByRole("button", { name: "Next" }));
    await screen.findByRole("dialog", { name: "b.jpg" });
    // the close comes within the hash writer's quiet time
    await fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "b.jpg" })).toBeNull());
    await waitFor(() => expect(history.state?.depth).toBe(1));
    history.forward();
    await screen.findByRole("dialog", { name: "b.jpg" });
    expect(location.hash).toContain("/pics/b.jpg");
  });

  it("clearing the Query with the phone Sources sheet open goes back onto the Query entry: the Start panel with the sheet open", async () => {
    vi.stubGlobal("matchMedia", (q: string) => ({ matches: q === PHONE_QUERY, media: q, addEventListener() {}, removeEventListener() {} }));
    server();
    await open();
    await type("jpg");
    await hashIs("#q=jpg");
    await fireEvent.click(screen.getByRole("button", { name: "Sources" }));
    await screen.findByRole("dialog", { name: "Sources" });
    await hashHas("sheet=sources");
    await type("");
    await waitFor(() => expect(startPanel()).not.toBeNull());
    await waitFor(() => expect(history.state?.depth).toBe(1));
    expect(screen.queryByRole("dialog", { name: "Sources" })).not.toBeNull();
    await waitFor(() => expect(location.hash).toContain("sheet=sources"), { timeout: 2000 });
    expect(location.hash).not.toContain("q=");
    // Back from there closes the sheet on the Start panel
    await goBack();
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Sources" })).toBeNull());
    expect(startPanel()).not.toBeNull();
  });

  it("opens a phone sheet with one push, and Back closes it", async () => {
    vi.stubGlobal("matchMedia", (q: string) => ({ matches: q === PHONE_QUERY, media: q, addEventListener() {}, removeEventListener() {} }));
    server();
    const push = vi.spyOn(history, "pushState");
    await open();
    await type("jpg");
    await hashIs("#q=jpg");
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
    await hashIs("#q=jpg");
    const send = vi.spyOn(Host.prototype, "send");
    await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
    await fireEvent.click(screen.getByRole("menuitem", { name: "Account…" }));
    await screen.findByRole("navigation", { name: "Settings categories" });
    expect(location.pathname).toBe("/settings");
    await fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
    await waitFor(() => expect(location.pathname).toBe("/"));
    await waitFor(() => expect(queryField().value).toBe("jpg"));
    await waitFor(() => expect(screen.queryByRole("navigation", { name: "Settings categories" })).toBeNull());
    // closing the dialog shows the window already: the model is not taken to the entry
    expect(send.mock.calls.some(([e]) => typeof e === "object" && e !== null && "WindowStateNavigated" in e)).toBe(false);
    await goBack();
    await waitFor(() => expect(startPanel()).not.toBeNull());
    expect(location.pathname).toBe("/");
  });

  describe("Back and Forward from the Settings dialog with something pending (settings-save/14)", () => {
    const settingsNav = () => screen.queryByRole("navigation", { name: "Settings categories" });
    const dialog = () => document.querySelector<HTMLElement>(".settings-dialog");
    const question = () => screen.queryByRole("alertdialog", { name: "Save your changes before closing?" });
    const answer = (name: string) => fireEvent.click(within(question()!).getByRole("button", { name }));
    const limit = () => screen.getByLabelText("Entries to keep") as HTMLInputElement;
    const category = (name: string | RegExp) => fireEvent.click(within(settingsNav()!).getByRole("button", { name }));
    const onSettings = () => waitFor(() => expect(location.pathname).toBe("/settings"));
    const tick = () => new Promise((r) => setTimeout(r, 20));

    /** The search window on `jpg` with the Settings dialog over it: Start panel, search, Settings. */
    const openOverSearch = async (name: string | RegExp = "General") => {
      await open();
      await type("jpg");
      await hashIs("#q=jpg");
      await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Account…" }));
      await screen.findByRole("navigation", { name: "Settings categories" });
      await category(name);
    };
    const typeLimit = async () => {
      limit().focus();
      await fireEvent.input(limit(), { target: { value: "77" } });
    };
    /** Back or Forward that is undone: the app is on the Settings entry again, with the question. */
    const asked = async () => {
      await waitFor(() => expect(question()).not.toBeNull());
      expect(location.pathname).toBe("/settings");
    };
    const addLink = async () => {
      const own = within(await screen.findByRole("group", { name: "Your own links, which win over the Admin's" }));
      await fireEvent.input(own.getByLabelText("New path prefix"), { target: { value: "/media/docs" } });
      await fireEvent.input(own.getByLabelText("New web address"), { target: { value: "https://mine.example/docs" } });
    };
    /** A Save under way: the footer's Save waits for a store the Server has not answered. */
    const saveUnderWay = async () => {
      let answerStore!: (status?: number) => void;
      const stored = new Promise<Response>((r) => (answerStore = (status = 200) => r(new Response("{}", { status }))));
      const searches = server(undefined, () => stored);
      await openOverSearch("Opening files");
      await addLink();
      await fireEvent.click(within(screen.getByRole("contentinfo")).getByRole("button", { name: "Save" }));
      await screen.findByText("Saving, then closing…");
      return { searches, answerStore };
    };
    /** Holds the app's own step back to the dialog's entry until it is called. */
    const holdTravel = (way: "back" | "forward") => {
      const spy = vi.spyOn(history, way).mockImplementation(() => {});
      return () => {
        expect(spy).toHaveBeenCalled();
        spy.mockRestore();
        history[way]();
      };
    };
    const userBack = async () => {
      const arrived = popped();
      history.go(-1);
      await arrived;
    };

    it("keeps the dialog and what was typed, saves nothing and asks, without a new entry or any change behind it", async () => {
      const searches = server();
      await openOverSearch();
      await typeLimit();
      const shown = dialog();
      const push = vi.spyOn(history, "pushState");
      const send = vi.spyOn(Host.prototype, "send");
      const length = history.length;
      const searched = searches.length;
      history.back();
      await asked();
      expect(dialog()).toBe(shown);
      expect(limit().value).toBe("77");
      expect(localStorage.getItem("locate64:/:preferences") ?? "").not.toContain("77");
      expect(history.length).toBe(length);
      expect(push).not.toHaveBeenCalled();
      expect(searches.length).toBe(searched);
      expect(send.mock.calls.some(([e]) => typeof e === "object" && e !== null && "WindowStateNavigated" in e)).toBe(false);
      expect(queryField().value).toBe("jpg");
    });

    it("takes Back on the question for Keep editing, leaves the focus and the caret, and asks again at the next Back", async () => {
      server();
      await openOverSearch();
      await typeLimit();
      limit().setSelectionRange(1, 1);
      const length = history.length;
      history.back();
      await asked();
      history.back();
      await waitFor(() => expect(question()).toBeNull());
      await onSettings();
      await waitFor(() => expect(document.activeElement).toBe(limit()));
      expect(limit().selectionStart).toBe(1);
      expect(limit().value).toBe("77");
      history.back();
      await asked();
      expect(history.length).toBe(length);
    });

    it.each(["Discard", "Save"])("after %s shows the search window on its entry, and one more Back reaches the Start panel", async (choice) => {
      server();
      await openOverSearch();
      await typeLimit();
      const length = history.length;
      history.back();
      await asked();
      await answer(choice);
      await waitFor(() => expect(settingsNav()).toBeNull());
      await waitFor(() => expect(location.pathname).toBe("/"));
      expect(queryField().value).toBe("jpg");
      expect(history.length).toBe(length);
      await goBack();
      await waitFor(() => expect(startPanel()).not.toBeNull());
      expect(location.pathname).toBe("/");
      expect(history.length).toBe(length);
    });

    it("closes in one Back when nothing is pending", async () => {
      server();
      await openOverSearch();
      const forward = vi.spyOn(history, "forward");
      await goBack();
      expect(settingsNav()).toBeNull();
      expect(location.pathname).toBe("/");
      expect(forward).not.toHaveBeenCalled();
      expect(queryField().value).toBe("jpg");
    });

    it("comes back and asks once when Back jumped several entries", async () => {
      const searches = server();
      await openOverSearch();
      await typeLimit();
      const shown = dialog();
      const length = history.length;
      const searched = searches.length;
      history.go(-2);
      await asked();
      await tick();
      expect(question()).not.toBeNull();
      expect(dialog()).toBe(shown);
      expect(history.length).toBe(length);
      expect(searches.length).toBe(searched);
      expect(queryField().value).toBe("jpg");
    });

    it("comes back and asks once when Back is pressed again before the dialog's entry is reached", async () => {
      server();
      await openOverSearch();
      await typeLimit();
      const release = holdTravel("forward");
      await userBack();
      await userBack();
      release();
      await asked();
      await tick();
      expect(question()).not.toBeNull();
      expect(limit().value).toBe("77");
    });

    it("asks at a Back while a Save is under way with something pending", async () => {
      const { answerStore } = await saveUnderWay();
      await category("General");
      await typeLimit();
      const length = history.length;
      history.back();
      await asked();
      expect(limit().value).toBe("77");
      expect(history.length).toBe(length);
      answerStore();
    });

    it("leaves it to the model when only a store is on its way: CloseRequested, as for Esc, which closes onto the search window", async () => {
      const { answerStore } = await saveUnderWay();
      const send = vi.spyOn(SettingsHost.prototype, "send");
      const length = history.length;
      history.back();
      await waitFor(() => expect(send).toHaveBeenCalledWith("CloseRequested"));
      await waitFor(() => expect(location.pathname).toBe("/"));
      expect(settingsNav()).toBeNull();
      expect(history.length).toBe(length);
      answerStore();
    });

    it("ends on the search window's entry when the Save finishes before the dialog's entry is reached again", async () => {
      const { searches, answerStore } = await saveUnderWay();
      const length = history.length;
      const searched = searches.length;
      const release = holdTravel("forward");
      await userBack();
      expect(settingsNav()).not.toBeNull();
      answerStore();
      await waitFor(() => expect(settingsNav()).toBeNull());
      release();
      await tick();
      expect(settingsNav()).toBeNull();
      expect(location.pathname).toBe("/");
      expect(history.state?.settingsOverSearch).not.toBe(true);
      expect(history.length).toBe(length);
      expect(searches.length).toBe(searched);
      await goBack();
      await waitFor(() => expect(startPanel()).not.toBeNull());
    });

    it("is not left travelling by a 401 that ends the session", async () => {
      const { answerStore } = await saveUnderWay();
      holdTravel("forward"); // the step back to the dialog's entry has not arrived when the session ends
      await userBack();
      answerStore(401);
      await screen.findByLabelText("Password");
      vi.mocked(history.forward).mockClear();
      // signed out, a further Back is an ordinary one again
      await userBack();
      expect(history.forward).not.toHaveBeenCalled();
      expect(location.hash).toBe("");
      await fireEvent.input(screen.getByLabelText("Username"), { target: { value: "bob" } });
      await fireEvent.input(screen.getByLabelText("Password"), { target: { value: "pw" } });
      await fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
      await screen.findByRole("combobox", { name: /Search files/ });
      const push = vi.spyOn(history, "pushState");
      await type("png");
      await waitFor(() => expect(push).toHaveBeenCalled());
    });

    /** The page comes back from the back/forward cache: no `popstate`, a `pageshow`. */
    const pageShown = (persisted = true) => window.dispatchEvent(Object.assign(new Event("pageshow"), { persisted }));

    it("takes the step again on a page back from the cache, when the return never landed", async () => {
      server();
      await openOverSearch();
      await typeLimit();
      holdTravel("forward");
      await userBack();
      pageShown(false);
      expect(history.forward).toHaveBeenCalledTimes(1);
      vi.mocked(history.forward).mockRestore();
      pageShown();
      await asked();
      expect(limit().value).toBe("77");
    });

    it("asks on a page back from the cache that is on the dialog's entry already", async () => {
      server();
      await openOverSearch();
      await typeLimit();
      const release = holdTravel("forward");
      await userBack();
      // the return arrives where the page is not told: in the cache
      window.addEventListener("popstate", (e) => e.stopImmediatePropagation(), { capture: true, once: true });
      release();
      await tick();
      expect(question()).toBeNull();
      pageShown();
      await asked();
    });

    it("remembers the Settings entry it arrived on, also when that is another one", async () => {
      // the dialog loaded at its own address, the search window above it, and above that a second entry for the dialog
      history.replaceState({}, "", "/settings");
      server();
      await open();
      await screen.findByRole("navigation", { name: "Settings categories" });
      const close = () => fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
      await close();
      await type("jpg");
      await hashIs("#q=jpg");
      await fireEvent.click(await screen.findByRole("button", { name: /Account/ }));
      await fireEvent.click(screen.getByRole("menuitem", { name: "Account…" }));
      await screen.findByRole("navigation", { name: "Settings categories" });
      await goBack();
      await waitFor(() => expect(settingsNav()).toBeNull());
      const reopened = popped();
      history.go(-1);
      await reopened;
      await screen.findByRole("navigation", { name: "Settings categories" });
      expect(history.state?.settingsOverSearch).not.toBe(true);
      await category("General");
      await typeLimit();
      const release = holdTravel("back");
      const left = popped();
      history.go(1);
      await left;
      // Forward again before the step back: onto the other Settings entry
      const onOther = popped();
      history.go(1);
      await onOther;
      expect(history.state?.settingsOverSearch).toBe(true);
      await answer("Keep editing");
      vi.mocked(history.back).mockRestore();
      const forward = vi.spyOn(history, "forward");
      history.back();
      await asked();
      expect(forward).toHaveBeenCalled();
      expect(history.state?.settingsOverSearch).toBe(true);
    });

    it("does not hold a Back while a resync has the dialog off the page", async () => {
      const state = { user: { username: "u", is_admin: false } as object | null, held: undefined as Promise<unknown> | undefined };
      server(state);
      await openOverSearch();
      await typeLimit();
      state.held = new Promise(() => {});
      FakeEventSource.last!.emit("resync");
      await waitFor(() => expect(settingsNav()).toBeNull());
      const forward = vi.spyOn(history, "forward");
      await goBack();
      expect(forward).not.toHaveBeenCalled();
      expect(location.pathname).toBe("/");
    });

    it("asks at a Forward away from Settings loaded at its own address, and adds no entry on Discard", async () => {
      history.replaceState({}, "", "/settings");
      server();
      await open();
      await screen.findByRole("navigation", { name: "Settings categories" });
      // closing pushes the search window, Back shows the dialog on its own entry again
      await fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
      await waitFor(() => expect(settingsNav()).toBeNull());
      await goBack();
      await screen.findByRole("navigation", { name: "Settings categories" });
      await category("General");
      await typeLimit();
      const length = history.length;
      const push = vi.spyOn(history, "pushState");
      history.forward();
      await asked();
      expect(history.length).toBe(length);
      expect(push).not.toHaveBeenCalled();
      expect(limit().value).toBe("77");
      await answer("Discard");
      await waitFor(() => expect(location.pathname).toBe("/"));
      expect(settingsNav()).toBeNull();
      expect(history.length).toBe(length);
    });

    it("goes back to the search window when a Save finishes while returning to a dialog that has none below it", async () => {
      history.replaceState({}, "", "/settings");
      let answerStore!: () => void;
      const stored = new Promise<Response>((r) => (answerStore = () => r(new Response("{}", { status: 200 }))));
      server(undefined, () => stored);
      await open();
      await screen.findByRole("navigation", { name: "Settings categories" });
      await fireEvent.click(document.querySelector<HTMLElement>(".settings-bar button")!);
      await goBack();
      await screen.findByRole("navigation", { name: "Settings categories" });
      await category("Opening files");
      await addLink();
      await fireEvent.click(within(screen.getByRole("contentinfo")).getByRole("button", { name: "Save" }));
      await screen.findByText("Saving, then closing…");
      const length = history.length;
      const release = holdTravel("back");
      const arrived = popped();
      history.go(1);
      await arrived;
      answerStore();
      await waitFor(() => expect(settingsNav()).toBeNull());
      release();
      await tick();
      expect(location.pathname).toBe("/");
      expect(settingsNav()).toBeNull();
      expect(history.length).toBe(length);
    });
  });
});
