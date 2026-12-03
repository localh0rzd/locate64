import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { tick } from "svelte";
import { afterEach, describe, expect, it } from "vitest";
import Settings from "../src/components/Settings.svelte";
import Sidebar from "../src/components/Sidebar.svelte";
import { setLanguage } from "../src/lib/i18n.svelte";
import { buildPlatform, buildSettingsPlatform } from "../src/lib/platform";
import type { Model, SettingsModel, ViewState } from "../src/lib/types";

// These tests run the real models: they need `npm run wasm` (scripts/build-wasm.sh).
const wasmFile = join(process.cwd(), "src/lib/wasm/locate64_wasm_bg.wasm");
const built = existsSync(wasmFile);

afterEach(() => {
  cleanup();
  setLanguage("en");
});

/** Both models, as the page runs them: the search window's one is what the Settings section renders and sends to. */
async function open(opts: { localSearch?: boolean; guest?: boolean; language?: "en" | "de" } = {}) {
  const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
  wasm.initSync({ module: readFileSync(wasmFile) });
  const localSearch = (opts.localSearch ?? true) && !opts.guest;
  const platform = buildPlatform({
    navigator: { language: "en-US" },
    timeZone: "Europe/Berlin",
    serverName: "Home",
    contentPermission: true,
    localSearch,
    viewer: opts.guest ? "guest" : undefined,
  });
  const model: Model = new wasm.SearchWindowModel(
    JSON.stringify([
      { id: "media", server: "https://h.example", display_name: "Media" },
      { id: "docs", server: "https://h.example", display_name: "Docs" },
    ]),
    JSON.stringify(platform),
  );
  const settings: SettingsModel = new wasm.SettingsWindowModel(
    JSON.stringify(buildSettingsPlatform({ navigator: { language: "en-US" }, server: "https://h.example/app", admin: false, localSearch, viewer: opts.guest ? "guest" : undefined })),
  );
  const commands: any[] = [];
  const view = (): ViewState => JSON.parse(model.view());
  let rerender: ((p: any) => Promise<void>) | undefined;
  let props: any;
  const send = async (e: unknown) => {
    commands.push(...JSON.parse(model.dispatch(JSON.stringify(e))));
    await rerender?.({ ...props, search: { view: view(), send } });
  };
  setLanguage(opts.language ?? "en");
  props = { view: JSON.parse(settings.view()), server: "https://h.example/app", send: () => {}, onback: () => {} };
  const r = render(Settings, { ...props, search: { view: view(), send } });
  rerender = r.rerender as any;
  await rerender?.({ ...props, search: { view: view(), send } });
  await tick();
  return { send, commands, view, model, unmount: r.unmount, settingsView: props.view };
}

describe.skipIf(!built)("the Settings page's Search locally section", () => {
  it("is hidden while Platform.local_search is off, and for the Guest", async () => {
    await open({ localSearch: false });
    expect(screen.queryByRole("heading", { name: "Search locally" })).toBeNull();
    cleanup();
    await open({ guest: true });
    expect(screen.queryByRole("heading", { name: "Search locally" })).toBeNull();
    expect(screen.queryByRole("checkbox", { name: /locally/ })).toBeNull();
  });

  it("lists the Databases with a toggle each and asks the model for the storage figures when it opens", async () => {
    const { commands } = await open();
    expect(screen.getByRole("heading", { name: "Search locally" })).toBeTruthy();
    expect(screen.getByRole("checkbox", { name: /Search Media locally/ })).toBeTruthy();
    expect(screen.getByRole("checkbox", { name: /Search Docs locally/ })).toBeTruthy();
    expect(commands).toContainEqual({ EstimateStorage: { sources: ["media", "docs"] } });
  });

  it("shows the browser's usage and quota, and each Export size and what is stored", async () => {
    const { send } = await open();
    expect(document.querySelector("#search-locally [role=status]")!.textContent).toMatch(/Reading/);
    await send({ SearchLocallyToggled: { source: "media", enabled: true } });
    await send({ ExportSizeReceived: { source: "media", bytes: 1024, stored_bytes: null } });
    await send({ SearchLocallyConfirmed: { source: "media" } });
    await send({
      StorageEstimated: {
        usage: 5 * 1024 * 1024,
        quota: 2 * 1024 * 1024 * 1024,
        databases: [
          { source: "media", export_size: 3 * 1024 * 1024, stored_bytes: 2 * 1024 * 1024 },
          { source: "docs", export_size: null, stored_bytes: null },
        ],
      },
    });
    expect(document.querySelector(".storage-estimate")!.textContent).toMatch(/5(\.0)? MiB.*2(\.0)? GiB/);
    const media = document.querySelector("[data-database=media]")!;
    expect(media.textContent).toMatch(/Export size: 3(\.0)? MiB/);
    expect(media.textContent).toMatch(/Stored here: 2(\.0)? MiB/);
    expect(document.querySelector("[data-database=docs]")!.textContent).toMatch(/Export size unknown/);
    expect(document.querySelector("[data-database=docs]")!.textContent).not.toMatch(/Stored here/);
  });

  it("says unknown, not zero, when the stored bytes could not be read", async () => {
    const { send } = await open();
    await send({ SearchLocallyToggled: { source: "media", enabled: true } });
    await send({ ExportSizeReceived: { source: "media", bytes: 1024, stored_bytes: null } });
    await send({ SearchLocallyConfirmed: { source: "media" } });
    await send({ SyncFinished: { source: "media" } });
    await send({ StorageEstimated: { usage: 1, quota: 2, databases: [{ source: "media", export_size: null, stored_bytes: null }] } });
    const media = document.querySelector("[data-database=media]")!.textContent!;
    expect(media).toMatch(/Stored here: unknown/);
    expect(media).not.toMatch(/0 B/);
    // the size the confirmation looked up stays, a report without one does not erase it
    expect(media).toMatch(/Export size: 1(\.0)? KiB/);
  });

  it("shows no unknown stored bytes while the Database syncs", async () => {
    const { send } = await open();
    await send({ SearchLocallyToggled: { source: "media", enabled: true } });
    await send({ ExportSizeReceived: { source: "media", bytes: 1024, stored_bytes: null } });
    await send({ SearchLocallyConfirmed: { source: "media" } });
    await send({ StorageEstimated: { usage: 1, quota: 2, databases: [{ source: "media", export_size: 1024, stored_bytes: null }] } });
    expect(document.querySelector("[data-database=media]")!.textContent).not.toMatch(/Stored here/);
    await send({ SyncFinished: { source: "media" } });
    expect(document.querySelector("[data-database=media]")!.textContent).toMatch(/Stored here: unknown/);
  });

  it("says so when the browser cannot give an estimate", async () => {
    const { send } = await open();
    await send({ StorageEstimated: { usage: null, quota: null, databases: [] } });
    expect(document.querySelector(".storage-estimate")!.textContent).toMatch(/cannot say/);
  });

  it("toggles through the same events and the same model as the sidebar, so the two agree", async () => {
    const { commands, view, send } = await open();
    await fireEvent.click(screen.getByRole("checkbox", { name: /Search Media locally/ }));
    expect(commands).toContainEqual({ LookUpExportSize: { source: "media" } });
    expect(screen.getByRole("alertdialog")).toBeTruthy();
    await send({ ExportSizeReceived: { source: "media", bytes: 4096, stored_bytes: null } });
    await fireEvent.click(screen.getByRole("button", { name: "Sync" }));
    expect(commands).toContainEqual({ SyncSource: { source: "media", trigger: "Manual" } });
    // the sidebar, drawn from the same model afterwards (the user returns to the search window), shows the toggle on
    cleanup();
    render(Sidebar, { view: view(), send: () => {} });
    expect((screen.getByRole("checkbox", { name: /Search Media locally/ }) as HTMLInputElement).checked).toBe(true);
    expect((screen.getByRole("checkbox", { name: /Search Docs locally/ }) as HTMLInputElement).checked).toBe(false);
  });

  it("a toggle turned on in the sidebar shows on in Settings, and turning it off there discards the index", async () => {
    const { send, commands } = await open();
    await send({ SearchLocallyToggled: { source: "docs", enabled: true } });
    await send({ ExportSizeReceived: { source: "docs", bytes: 1, stored_bytes: null } });
    await send({ SearchLocallyConfirmed: { source: "docs" } });
    expect((screen.getByRole("checkbox", { name: /Search Docs locally/ }) as HTMLInputElement).checked).toBe(true);
    await fireEvent.click(screen.getByRole("checkbox", { name: /Search Docs locally/ }));
    expect(commands).toContainEqual({ DiscardSyncedIndex: { source: "docs" } });
  });

  it("tells the model when the list closes: a later report is not taken", async () => {
    const { unmount, model } = await open();
    unmount();
    model.dispatch(JSON.stringify({ StorageEstimated: { usage: 1, quota: 2, databases: [] } }));
    expect(JSON.parse(model.view()).search_locally_storage).toBeNull();
  });

  it("is in German", async () => {
    await open({ language: "de" });
    expect(screen.getByRole("heading", { name: "Lokal durchsuchen" })).toBeTruthy();
    expect(screen.getByRole("checkbox", { name: /Media lokal durchsuchen/ })).toBeTruthy();
  });
});
