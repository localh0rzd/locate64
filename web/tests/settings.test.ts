import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { tick } from "svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import Settings from "../src/components/Settings.svelte";
import { setLanguage } from "../src/lib/i18n.svelte";
import { buildSettingsPlatform } from "../src/lib/platform";
import { SettingsHost } from "../src/lib/settings-host";
import { LocalState } from "../src/lib/storage";
import type { SettingsCategory, SettingsModel, SettingsViewState } from "../src/lib/types";

// These tests run the real settings model: they need `npm run wasm` (scripts/build-wasm.sh).
const wasmFile = join(process.cwd(), "src/lib/wasm/locate64_wasm_bg.wasm");
const built = existsSync(wasmFile);

const BASE = "https://h.example/locate64/";
const SERVER = "https://h.example/locate64";
const TOKENS = [
  { id: 4, name: "laptop", created: 1_700_000_000 },
  { id: 9, name: "phone", created: 1_700_100_000 },
];

/** A browser's storage that outlives a "reload" (a second `open` with the same one). */
function browserStorage() {
  const map = new Map<string, string>();
  return {
    map,
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => void map.set(k, v),
    removeItem: (k: string) => void map.delete(k),
  };
}

type Answer = (url: string, init?: RequestInit) => Response | Promise<Response>;

async function open(storage = browserStorage(), answer: Answer = (url) => new Response(JSON.stringify(url.endsWith("api/v1/web-links") ? { admin: [], own: [] } : TOKENS), { status: 200 }), category?: SettingsCategory) {
  const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
  wasm.initSync({ module: readFileSync(wasmFile) });
  const model: SettingsModel = new wasm.SettingsWindowModel(
    JSON.stringify(buildSettingsPlatform({ navigator: { language: "en-US" }, server: SERVER, admin: false })),
  );
  const requests: { url: string; method: string; headers: Record<string, string> }[] = [];
  const state = new LocalState(storage, "/locate64/");
  const back = vi.fn();
  const notices: string[] = [];
  const cleared = vi.fn();
  let alive = true;
  let rerender: ((props: any) => Promise<void>) | undefined;
  const host: SettingsHost = new SettingsHost(model, {
    fetch: (async (url: string, init?: RequestInit) => {
      requests.push({ url, method: init?.method ?? "GET", headers: (init?.headers ?? {}) as Record<string, string> });
      return answer(url, init);
    }) as unknown as typeof fetch,
    base: BASE,
    state,
    onView: (v: SettingsViewState) => queueMicrotask(() => alive && void rerender?.({ view: v })),
    onNotice: (m) => void notices.push(m.id),
    onHistoryCleared: cleared,
    onLanguage: setLanguage,
    onSignedOut: () => {},
    onClose: () => back(),
  });
  host.start();
  if (category) host.send({ SettingsOpened: { category } });
  const result = render(Settings, { view: host.view(), server: SERVER, send: (e: any) => host.send(e) });
  rerender = result.rerender as any;
  stops.push(() => {
    alive = false;
    host.close();
  });
  await new Promise((r) => setTimeout(r, 0)); // the token list answers
  await tick();
  return { host, requests, storage, back, notices, cleared };
}

const stops: (() => void)[] = [];
afterEach(async () => {
  for (const stop of stops.splice(0)) stop();
  await tick();
  cleanup();
  await tick();
  setLanguage("en");
});

describe.skipIf(!built)("the settings page renders the model's non-Admin web sections by category", () => {
  it("shows Remap rules, Appearance, History, API tokens and the Saved searches link by category, and nothing native", async () => {
    const headings = () => screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent);
    await open();
    expect(headings()).toEqual(["Appearance", "History"]);
    await fireEvent.click(screen.getByRole("button", { name: "Opening files" }));
    expect(headings()).toEqual(["Web links", "Remap rules"]);
    await fireEvent.click(screen.getByRole("button", { name: "Account" }));
    expect(headings()).toEqual(["API tokens", "Saved searches"]);
  });

  it("keeps Remap rules in the browser's storage across a reload, and lets the User edit, move and remove them", async () => {
    const first = await open(undefined, undefined, "WebLinks");
    await fireEvent.input(screen.getAllByLabelText("Published path").at(-1)!, { target: { value: "/media" } });
    await fireEvent.input(screen.getAllByLabelText("Target on this machine").at(-1)!, { target: { value: "/mnt/media" } });
    await fireEvent.click(screen.getByRole("button", { name: "Add rule" }));
    await fireEvent.input(screen.getAllByLabelText("Published path").at(-1)!, { target: { value: "/docs" } });
    await fireEvent.input(screen.getAllByLabelText("Target on this machine").at(-1)!, { target: { value: "/mnt/docs" } });
    await fireEvent.click(screen.getByRole("button", { name: "Add rule" }));
    await waitFor(() => expect(screen.getAllByRole("button", { name: "Remove" })).toHaveLength(2));
    expect(JSON.parse(first.storage.map.get("locate64:/locate64/:remap:" + SERVER)!)).toEqual([
      { from: "/media", to: "/mnt/media" },
      { from: "/docs", to: "/mnt/docs" },
    ]);

    await fireEvent.click(screen.getAllByRole("button", { name: "Move up" })[1]!);
    await waitFor(() => expect((screen.getAllByDisplayValue(/^\/(media|docs)$/) as HTMLInputElement[]).map((i) => i.value)).toEqual(["/docs", "/media"]));

    // a reload: a new model over the same storage
    cleanup();
    stops.splice(0).forEach((s) => s());
    await open(first.storage, undefined, "WebLinks");
    expect((screen.getAllByDisplayValue(/^\/(media|docs)$/) as HTMLInputElement[]).map((i) => i.value)).toEqual(["/docs", "/media"]);

    await fireEvent.click(screen.getAllByRole("button", { name: "Remove" })[0]!);
    await waitFor(() => expect(screen.getAllByRole("button", { name: "Remove" })).toHaveLength(1));
    expect(JSON.parse(first.storage.map.get("locate64:/locate64/:remap:" + SERVER)!)).toEqual([{ from: "/media", to: "/mnt/media" }]);
  });

  it("says why the model refused a rule, and keeps what was typed", async () => {
    await open(undefined, undefined, "WebLinks");
    await fireEvent.input(screen.getByLabelText("Published path"), { target: { value: "media" } });
    await fireEvent.input(screen.getByLabelText("Target on this machine"), { target: { value: "/mnt/media" } });
    await fireEvent.click(screen.getByRole("button", { name: "Add rule" }));
    expect((await screen.findByRole("alert")).textContent).toBe("The Published path must start with /");
    expect((screen.getByLabelText("Published path") as HTMLInputElement).value).toBe("media");
  });

  it("tells the model what is typed into a rule, and keeps a refused edit in its box", async () => {
    const page = await open(undefined, undefined, "WebLinks");
    await fireEvent.input(screen.getByLabelText("Published path"), { target: { value: "/media" } });
    await fireEvent.input(screen.getByLabelText("Target on this machine"), { target: { value: "/mnt/media" } });
    await fireEvent.click(screen.getByRole("button", { name: "Add rule" }));
    await waitFor(() => expect(screen.getAllByRole("button", { name: "Remove" })).toHaveLength(1));
    const rule = () => page.host.view().remap.servers[0]!.rules[0]!;
    const from = () => screen.getAllByLabelText("Published path")[0] as HTMLInputElement;

    await fireEvent.input(from(), { target: { value: "med" } });
    expect(rule().typed).toEqual({ from: "med", to: "/mnt/media" });
    expect(rule().from).toBe("/media");
    expect(page.host.view().footer.button).toBe("Save");

    await fireEvent.change(from(), { target: { value: "med" } });
    expect((await screen.findByRole("alert")).textContent).toBe("The Published path must start with /");
    expect(from().value).toBe("med");

    await fireEvent.input(from(), { target: { value: "/media" } });
    expect(rule().typed).toBeNull();
    expect(page.host.view().footer.button).toBe("Close");
  });

  it("keeps the room of the rules' error line, so a line that comes on blur moves no button (the focus rule)", async () => {
    await open(undefined, undefined, "WebLinks");
    const room = () => document.querySelectorAll("#remap .remap-status");
    expect(room()).toHaveLength(1);
    await fireEvent.input(screen.getByLabelText("Published path"), { target: { value: "media" } });
    await fireEvent.input(screen.getByLabelText("Target on this machine"), { target: { value: "/mnt/media" } });
    await fireEvent.click(screen.getByRole("button", { name: "Add rule" }));
    await screen.findByRole("alert");
    expect(room()).toHaveLength(1);
    expect(room()[0]!.querySelector("[role=alert]")).not.toBeNull();
  });

  it("tests a path against the rules", async () => {
    await open(undefined, undefined, "WebLinks");
    await fireEvent.input(screen.getByLabelText("Published path"), { target: { value: "/media" } });
    await fireEvent.input(screen.getByLabelText("Target on this machine"), { target: { value: "/mnt/media" } });
    await fireEvent.click(screen.getByRole("button", { name: "Add rule" }));
    await fireEvent.input(screen.getByLabelText("Test a path"), { target: { value: "/media/a.txt" } });
    expect((await screen.findByRole("status")).textContent).toContain("/mnt/media/a.txt");
  });

  it("stores the theme and the language, and a reload shows them", async () => {
    const first = await open();
    await fireEvent.change(screen.getByLabelText("Theme"), { target: { value: "Dark" } });
    await fireEvent.change(screen.getByLabelText("Language"), { target: { value: "de" } });
    await waitFor(() => expect(first.host.view().appearance.theme).toBe("Dark"));
    expect(JSON.parse(first.storage.map.get("locate64:/locate64/:preferences")!)).toMatchObject({ theme: "Dark" });
    expect(first.storage.map.get("locate64:/locate64/:language")).toBe('"de"');

    cleanup();
    stops.splice(0).forEach((s) => s());
    setLanguage("en");
    await open(first.storage);
    // the stored language took effect on its own: the page is German now
    expect((screen.getByLabelText("Thema") as HTMLSelectElement).value).toBe("Dark");
    expect((screen.getByLabelText("Sprache") as HTMLSelectElement).value).toBe("de");
  });

  it("validates the History limit while typed, stores a committed one, and clears History after a confirmation", async () => {
    const storage = browserStorage();
    storage.setItem("locate64:/locate64/:history", JSON.stringify(["a", "b"]));
    await open(storage);
    const limit = screen.getByLabelText("Entries to keep") as HTMLInputElement;
    await fireEvent.input(limit, { target: { value: "ten" } });
    expect((await screen.findByRole("alert")).textContent).toBe("Enter a whole number of Entries");
    await fireEvent.input(limit, { target: { value: "25" } });
    await fireEvent.keyDown(limit, { key: "Enter" });
    await waitFor(() => expect(JSON.parse(storage.map.get("locate64:/locate64/:preferences")!)).toMatchObject({ history_limit: 25 }));

    await fireEvent.click(screen.getByRole("button", { name: "Clear History" }));
    await fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Cancel" }));
    expect(storage.map.has("locate64:/locate64/:history")).toBe(true);
    await fireEvent.click(screen.getByRole("button", { name: "Clear History" }));
    await fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Clear History" }));
    await waitFor(() => expect(storage.map.has("locate64:/locate64/:history")).toBe(false));
  });

  it("tells the page when the model refuses an event, and when History is cleared", async () => {
    const { host, notices, cleared } = await open();
    host.send("NoSuchEvent");
    expect(notices).toEqual(["ui-state-error"]);
    await fireEvent.click(screen.getByRole("button", { name: "Clear History" }));
    await fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Clear History" }));
    await waitFor(() => expect(cleared).toHaveBeenCalledTimes(1));
  });

  it("lists the User's own API tokens from the Server's tokens endpoint", async () => {
    const { requests } = await open(undefined, undefined, "Account");
    expect(requests[0]).toMatchObject({ url: "https://h.example/locate64/api/v1/tokens", method: "GET" });
    expect(screen.getByText("laptop")).toBeTruthy();
    expect(screen.getByText("phone")).toBeTruthy();
    // dates are the browser's own formatting
    const day = new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short" }).format(new Date(1_700_000_000 * 1000));
    expect(screen.getByText(day)).toBeTruthy();
  });

  it("revokes a token with the CSRF header and drops its row; a refused revoke keeps the row and says so", async () => {
    let refuse = false;
    const answer: Answer = (url, init) =>
      init?.method === "DELETE" ? new Response(null, { status: refuse ? 500 : 204 }) : new Response(JSON.stringify(TOKENS), { status: 200 });
    const { requests } = await open(browserStorage(), answer, "Account");
    refuse = true;
    await fireEvent.click(screen.getAllByRole("button", { name: "Revoke" })[0]!);
    expect((await screen.findByRole("alert")).textContent).toBe("The API token could not be revoked");
    expect(screen.getByText("laptop")).toBeTruthy();
    refuse = false;
    await fireEvent.click(screen.getAllByRole("button", { name: "Revoke" })[0]!);
    await waitFor(() => expect(screen.queryByText("laptop")).toBeNull());
    const revoke = requests.filter((r) => r.method === "DELETE").at(-1)!;
    expect(revoke.url).toBe("https://h.example/locate64/api/v1/tokens/4");
    expect(revoke.headers["x-locate64-csrf"]).toBe("1");
    expect(screen.getByText("phone")).toBeTruthy();
  });

  it("says when the tokens cannot be listed, and lists them again on Reload", async () => {
    let failing = true;
    const answer: Answer = () => (failing ? new Response("no", { status: 500 }) : new Response(JSON.stringify(TOKENS), { status: 200 }));
    const { requests } = await open(browserStorage(), answer, "Account");
    expect((await screen.findByRole("alert")).textContent).toBe("The API tokens could not be loaded");
    failing = false;
    await fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    await waitFor(() => expect(screen.getByText("laptop")).toBeTruthy());
    expect(requests.filter((r) => r.method === "GET")).toHaveLength(2);
  });

  it("links back to the search window, where the Saved searches are", async () => {
    const { back } = await open(undefined, undefined, "Account");
    await fireEvent.click(screen.getByRole("link", { name: "Open the Saved searches" }));
    expect(back).toHaveBeenCalled();
  });
});
