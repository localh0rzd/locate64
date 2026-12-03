import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import Sidebar from "../src/components/Sidebar.svelte";
import { setLanguage } from "../src/lib/i18n.svelte";
import { buildPlatform } from "../src/lib/platform";
import type { Model, ViewState } from "../src/lib/types";

// These tests run the real model: they need `npm run wasm` (scripts/build-wasm.sh).
const wasmFile = join(process.cwd(), "src/lib/wasm/locate64_wasm_bg.wasm");
const built = existsSync(wasmFile);

async function open(opts: { metered?: boolean; guest?: boolean; localSearch?: boolean } = {}) {
  const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
  wasm.initSync({ module: readFileSync(wasmFile) });
  const platform = buildPlatform({
    navigator: { language: "en-US", connection: opts.metered ? { saveData: true } : undefined },
    timeZone: "Europe/Berlin",
    serverName: "Home",
    contentPermission: true,
    localSearch: opts.localSearch ?? true,
    viewer: opts.guest ? "guest" : undefined,
  });
  const model: Model = new wasm.SearchWindowModel(
    JSON.stringify([{ id: "media", server: "https://h.example", display_name: "Media" }]),
    JSON.stringify(platform),
  );
  const commands: any[] = [];
  const view = (): ViewState => JSON.parse(model.view());
  let rerender: (p: any) => Promise<void>;
  const send = async (e: unknown) => {
    commands.push(...JSON.parse(model.dispatch(JSON.stringify(e))));
    await rerender({ view: view(), send });
  };
  setLanguage("en");
  const r = render(Sidebar, { view: view(), send });
  rerender = r.rerender as any;
  return { send, commands, view };
}

afterEach(cleanup);

describe.skipIf(!built)("the Sidebar's Search locally", () => {
  it("offers a toggle on a Server Database, off by default", async () => {
    await open();
    const box = screen.getByRole("checkbox", { name: /Search Media locally/ }) as HTMLInputElement;
    expect(box.checked).toBe(false);
  });

  it("offers none to the Guest or without local search", async () => {
    await open({ guest: true });
    expect(screen.queryByRole("checkbox", { name: /locally/ })).toBeNull();
    cleanup();
    await open({ localSearch: false });
    expect(screen.queryByRole("checkbox", { name: /locally/ })).toBeNull();
  });

  it("asks for the Export size, and confirms only once it is known", async () => {
    const { send, commands } = await open();
    await fireEvent.click(screen.getByRole("checkbox", { name: /Search Media locally/ }));
    expect(commands).toContainEqual({ LookUpExportSize: { source: "media" } });
    const dialog = screen.getByRole("alertdialog");
    expect(dialog.textContent).toMatch(/Looking up/);
    expect((screen.getByRole("button", { name: "Sync" }) as HTMLButtonElement).disabled).toBe(true);
    await send({ ExportSizeReceived: { source: "media", bytes: 5 * 1024 * 1024, stored_bytes: 1024 * 1024 } });
    expect(screen.getByRole("alertdialog").textContent).toMatch(/5(\.0)? MiB/);
    expect(screen.getByRole("alertdialog").textContent).toMatch(/1(\.0)? MiB .*already/);
    await fireEvent.click(screen.getByRole("button", { name: "Sync" }));
    expect(commands).toContainEqual({ SyncSource: { source: "media", trigger: "Manual" } });
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("warns on a metered connection", async () => {
    const { send } = await open({ metered: true });
    await fireEvent.click(screen.getByRole("checkbox", { name: /Search Media locally/ }));
    await send({ ExportSizeReceived: { source: "media", bytes: 1000, stored_bytes: null } });
    expect(screen.getByRole("alertdialog").textContent).toMatch(/metered/i);
  });

  it("declining puts the toggle back off, and a failed lookup offers a retry", async () => {
    const { send, commands } = await open();
    await fireEvent.click(screen.getByRole("checkbox", { name: /Search Media locally/ }));
    await send({ ExportSizeFailed: { source: "media" } });
    expect(screen.getByRole("alertdialog").textContent).toMatch(/could not be looked up/);
    expect((screen.getByRole("button", { name: "Sync" }) as HTMLButtonElement).disabled).toBe(true);
    const before = commands.filter((c) => "LookUpExportSize" in c).length;
    await fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(commands.filter((c) => "LookUpExportSize" in c).length).toBe(before + 1);
    await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect((screen.getByRole("checkbox", { name: /Search Media locally/ }) as HTMLInputElement).checked).toBe(false);
  });

  it("shows progress while syncing and a failure, and then offers Sync now to try again, which asks the model", async () => {
    const { send, commands } = await open();
    await fireEvent.click(screen.getByRole("checkbox", { name: /Search Media locally/ }));
    await send({ ExportSizeReceived: { source: "media", bytes: 10, stored_bytes: null } });
    await fireEvent.click(screen.getByRole("button", { name: "Sync" }));
    expect(screen.queryByRole("button", { name: /Sync Media now/ })).toBeNull(); // not while it runs
    await send({ SyncProgressChanged: { source: "media", percent: 40 } });
    expect((screen.getByRole("progressbar") as HTMLProgressElement).value).toBe(40);
    await send({ SyncFailed: { source: "media" } });
    expect(screen.getByText(/sync failed/i)).toBeTruthy();
    const syncsBefore = commands.filter((c) => "SyncSource" in c).length;
    await fireEvent.click(screen.getByRole("button", { name: /Sync Media now/ }));
    expect(commands.filter((c) => "SyncSource" in c).length).toBe(syncsBefore + 1);
    expect(screen.queryByText(/sync failed/i)).toBeNull();
  });

  it("offers Sync now on a synced Database too", async () => {
    const { send } = await open();
    await fireEvent.click(screen.getByRole("checkbox", { name: /Search Media locally/ }));
    await send({ ExportSizeReceived: { source: "media", bytes: 10, stored_bytes: null } });
    await fireEvent.click(screen.getByRole("button", { name: "Sync" }));
    await send({ SyncFinished: { source: "media" } });
    expect(screen.getByRole("button", { name: /Sync Media now/ })).toBeTruthy();
  });

  it("a restoring Database shows loading and offers no toggle, until it is restored or the restore ended", async () => {
    const { send } = await open();
    await send({ SearchLocallyRestoring: { source: "media" } });
    const box = screen.getByRole("checkbox", { name: /Search Media locally/ }) as HTMLInputElement;
    expect(box.disabled).toBe(true);
    expect(screen.getByText(/Loading the local index of Media/)).toBeTruthy();
    await send({ SearchLocallyRestoreEnded: { source: "media" } });
    const again = screen.getByRole("checkbox", { name: /Search Media locally/ }) as HTMLInputElement;
    expect(again.disabled).toBe(false);
    expect(again.checked).toBe(false);
  });

  it("shows the row's storage warning", async () => {
    const { send } = await open();
    await send({ SearchLocallyRestored: { source: "media", age_secs: 5 } });
    await send({ SourceStorageChanged: { source: "media", problem: "Evicted" } });
    expect(screen.getByRole("note").textContent).toMatch(/\S/);
  });

  it("Escape right after the toggle was clicked declines, and the focus goes back to the toggle", async () => {
    const { commands } = await open();
    const box = screen.getByRole("checkbox", { name: /Search Media locally/ }) as HTMLInputElement;
    box.focus();
    await fireEvent.click(box);
    const dialog = screen.getByRole("alertdialog");
    await vi.waitFor(() => expect(dialog.contains(document.activeElement)).toBe(true));
    expect((document.activeElement as HTMLElement).textContent).toBe("Cancel");
    expect(dialog.getAttribute("aria-describedby")).toBeTruthy();
    expect(dialog.querySelector("[aria-live=polite]")).not.toBeNull();
    await fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(commands.some((c) => "SyncSource" in c)).toBe(false);
    await vi.waitFor(() => expect(document.activeElement).toBe(screen.getByRole("checkbox", { name: /Search Media locally/ })));
  });

  it("keeps the focus on Try again while the lookup is tried again", async () => {
    const { send } = await open();
    await fireEvent.click(screen.getByRole("checkbox", { name: /Search Media locally/ }));
    await send({ ExportSizeFailed: { source: "media" } });
    const retry = screen.getByRole("button", { name: "Try again" });
    retry.focus();
    await fireEvent.click(retry);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Try again" }));
    // the size arrives: Try again goes away, and the focus moves to Cancel instead of falling to the page
    await send({ ExportSizeReceived: { source: "media", bytes: 10, stored_bytes: null } });
    await vi.waitFor(() => expect((document.activeElement as HTMLElement).textContent).toBe("Cancel"));
    await fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("leaves the focus alone when it is on something outside the dialog as the size arrives", async () => {
    const { send } = await open();
    await fireEvent.click(screen.getByRole("checkbox", { name: /Search Media locally/ }));
    await vi.waitFor(() => expect((document.activeElement as HTMLElement).textContent).toBe("Cancel"));
    const outside = document.createElement("input");
    document.body.append(outside);
    outside.focus();
    await send({ ExportSizeReceived: { source: "media", bytes: 10, stored_bytes: null } });
    await new Promise((r) => setTimeout(r, 20));
    expect(document.activeElement).toBe(outside);
    outside.remove();
  });

  it("offers Sync now when a newer Index was not synced on a metered connection", async () => {
    const { send, commands } = await open({ metered: true });
    await fireEvent.click(screen.getByRole("checkbox", { name: /Search Media locally/ }));
    await send({ ExportSizeReceived: { source: "media", bytes: 10, stored_bytes: null } });
    await fireEvent.click(screen.getByRole("button", { name: "Sync" }));
    await send({ SyncFinished: { source: "media" } });
    expect(screen.queryByText(/newer Index available/)).toBeNull();
    await send({ IndexUpdated: { source: "media" } });
    expect(commands.filter((c) => "SyncSource" in c).length).toBe(1);
    expect(screen.getByText(/newer Index available/)).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: /Sync Media now/ }));
    expect(commands.filter((c) => "SyncSource" in c).length).toBe(2);
  });
});
