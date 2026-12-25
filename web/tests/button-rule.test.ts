import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createRawSnippet } from "svelte";
import { describe, expect, it, vi } from "vitest";
import InlineConfirm from "../src/components/InlineConfirm.svelte";
import Setup from "../src/components/Setup.svelte";
import SignIn from "../src/components/SignIn.svelte";
import StopConfirm from "../src/components/StopConfirm.svelte";
import SyncConfirm from "../src/components/SyncConfirm.svelte";
import SignInLinkDialog from "../src/components/admin/SignInLinkDialog.svelte";
import { built, json, openSettings, settle } from "./settings-support";

/** The names of the filled buttons on screen: accent, and danger. */
const filled = () => ({
  accent: [...document.querySelectorAll("button.accent")].map((b) => b.textContent!.trim()),
  danger: [...document.querySelectorAll("button.danger")].map((b) => b.textContent!.trim()),
});
const noop = () => {};

describe("one filled button per dialog", () => {
  it.each([
    ["the confirmation of a removal, red", () => render(InlineConfirm, { label: "Remove", confirmLabel: "Remove web link", onconfirm: noop, oncancel: noop, children: createRawSnippet(() => ({ render: () => "<span>sure?</span>" })) }), { accent: [], danger: ["Remove web link"] }],
    ["the Stop question", () => render(StopConfirm, { name: "docs", onstop: noop, onkeep: noop }), { accent: ["Stop"], danger: [] }],
    ["the sync question", () => render(SyncConfirm, { name: "docs", confirmation: { export_size: 5, stored_bytes: null, metered: false, lookup_failed: false }, onconfirm: noop, ondecline: noop, onretry: noop, opener: () => null }), { accent: ["Sync"], danger: [] }],
    ["the sign-in link", () => render(SignInLinkDialog, { user: "alice", url: "https://x", expires: 1, ondismiss: noop }), { accent: ["Copy"], danger: [] }],
    ["the sign-in page", () => render(SignIn, { onsubmit: noop, failure: null, onsetup: noop }), { accent: ["Sign in"], danger: [] }],
    ["the setup page", () => render(Setup, { onsubmit: async () => {}, onsignin: noop, failure: null }), { accent: ["Set the password"], danger: [] }],
  ])("%s", (_, draw, expected) => {
    draw();
    expect(filled()).toEqual(expected);
    cleanup();
  });

  it("is told apart by colour, in both schemes", () => {
    const css = readFileSync(join(process.cwd(), "src/app.css"), "utf8");
    expect(css).toMatch(/button\.accent\s*\{[^}]*background: var\(--accent\)/);
    expect(css).toMatch(/button\.danger\s*\{[^}]*background: var\(--danger\)/);
    expect(css).toMatch(/--on-fill: light-dark\(/);
  });
});

describe.skipIf(!built)("the folder wizard's one accent button", () => {
  it("is Next, not Go or Cancel", async () => {
    await openSettings({ admin: true, category: "IndexedFolders", route: (r) => (r.path.startsWith("api/v1/admin/browse") ? json({ path: "/", entries: [], truncated: false }) : undefined) });
    await fireEvent.click(screen.getByRole("button", { name: "Add a folder…" }));
    await settle();
    const wizard = screen.getByRole("dialog", { name: /folder/i });
    expect([...wizard.querySelectorAll("button.accent")].map((b) => b.textContent!.trim())).toEqual(["Next"]);
    expect(wizard.querySelectorAll("button.danger")).toHaveLength(0);
  });
});

describe("the sign-in link's keys, with the focus on the page", () => {
  it("are the dialog's: Tab comes back into it, and the page under it hears neither", async () => {
    const ondismiss = vi.fn();
    const under = vi.fn();
    render(SignInLinkDialog, { user: "alice", url: "https://x", expires: 1, ondismiss });
    window.addEventListener("keydown", under);
    await fireEvent.keyDown(document.body, { key: "Tab" });
    expect(screen.getByRole("dialog").contains(document.activeElement)).toBe(true);
    (document.activeElement as HTMLElement).blur();
    await fireEvent.keyDown(document.body, { key: "Escape" });
    expect(ondismiss).toHaveBeenCalledOnce();
    expect(under).not.toHaveBeenCalled();
    window.removeEventListener("keydown", under);
    cleanup();
  });
});
