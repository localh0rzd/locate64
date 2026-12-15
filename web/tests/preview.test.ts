import { readFileSync } from "node:fs";
import { join } from "node:path";
import { cleanup, render, screen, waitFor } from "@testing-library/svelte";
import { afterEach, describe, expect, it } from "vitest";
import Preview from "../src/components/Preview.svelte";
import { setLanguage } from "../src/lib/i18n.svelte";
import type { PreviewDescriptor } from "../src/lib/host";
import type { Row, ViewState } from "../src/lib/types";

afterEach(() => {
  cleanup();
  setLanguage("en");
});

const row = {
  source: "main",
  path: "/pub/a b.txt",
  hit: { name: "a b.txt", path: "/pub/a b.txt", mtime: 1_700_000_000 },
  display: { size: "10 B" },
} as unknown as Row;

function show(descriptor: PreviewDescriptor) {
  const view = { preview_target: row, preview_lock: null, preview_width: 360, phone: false } as unknown as ViewState;
  return render(Preview, {
    view,
    send: () => {},
    load: async () => descriptor,
    resolve: (url: string) => `http://server/base/${url}`,
  });
}

describe("the Preview pane renders descriptors", () => {
  it("shows text with markup as literal text in a pre", async () => {
    const { container } = show({ kind: "text", text: "<b>bold</b><script>alert(1)</script>", truncated: false });
    await waitFor(() => expect(container.querySelector("pre")).not.toBeNull());
    const pre = container.querySelector("pre")!;
    expect(pre.textContent).toBe("<b>bold</b><script>alert(1)</script>");
    expect(pre.querySelector("b, script")).toBeNull();
  });

  it("says when a text preview is cut", async () => {
    show({ kind: "text", text: "abc", truncated: true });
    await waitFor(() => expect(screen.getByText("Showing the first part of the file")).toBeTruthy());
  });

  it("shows an image, audio and video through the content URL", async () => {
    const image = show({ kind: "image", content_url: "api/v1/x/content?path=%2Fa" });
    await waitFor(() => expect(image.container.querySelector("img.preview-image")).not.toBeNull());
    expect(image.container.querySelector("img.preview-image")!.getAttribute("src")).toBe("http://server/base/api/v1/x/content?path=%2Fa");
    cleanup();
    const video = show({ kind: "video", content_url: "u" });
    await waitFor(() => expect(video.container.querySelector("video")).not.toBeNull());
    expect(video.container.querySelector("video")!.getAttribute("src")).toBe("http://server/base/u");
    expect(video.container.querySelector("video")!.hasAttribute("controls")).toBe(true);
    cleanup();
    const audio = show({ kind: "audio", content_url: "u" });
    await waitFor(() => expect(audio.container.querySelector("audio[controls]")).not.toBeNull());
  });

  it("lists an archive as a table with the count of what is left", async () => {
    const { container } = show({
      kind: "archive",
      entries: [
        { name: "a.txt", size: 5, mtime: 1_700_000_000, is_dir: false },
        { name: "dir/", size: 0, mtime: null, is_dir: true },
      ],
      truncated: true,
      remaining: 7,
      remaining_exact: false,
    });
    await waitFor(() => expect(container.querySelector("table")).not.toBeNull());
    const rows = [...container.querySelectorAll("tbody tr")].map((r) => r.textContent);
    expect(rows).toHaveLength(2);
    expect(rows[0]).toContain("a.txt");
    expect(rows[0]).toContain("5 B");
    expect(screen.getByText("at least 7 more Entries")).toBeTruthy();
  });

  it("shows the folder summary line", async () => {
    show({ kind: "folder", entry_count: 3, folder_size: 2048 });
    await waitFor(() => expect(screen.getByText("Folder · 3 Entries · 2.0 KiB")).toBeTruthy());
  });

  it("shows a Hit's own Folder size without asking the Server, which may be unreachable", async () => {
    const dir = { ...row, hit: { name: "docs", path: "/docs", type: "dir", mtime: 1_700_000_000, folder_size: 2048, entry_count: 1 } } as unknown as Row;
    let asked = 0;
    render(Preview, { view: { preview_target: dir, preview_lock: null, preview_width: 360, phone: false } as unknown as ViewState, send: () => {}, load: async () => (asked++, { kind: "none" }), resolve: (u: string) => u });
    expect(screen.getByText("Folder · 1 Entry · 2.0 KiB")).toBeTruthy();
    expect(asked).toBe(0);
  });

  it("leaves \"Loading…\" when a folder is replaced by a file at the same path", async () => {
    const dir = { ...row, hit: { name: "x", path: "/x", type: "dir", mtime: 1, folder_size: 2048, entry_count: 1 } } as unknown as Row;
    const file = { ...row, hit: { name: "x", path: "/x", type: "file", mtime: 1, folder_size: null, entry_count: null }, display: { size: "5 B" } } as unknown as Row;
    const props = (target: Row) => ({ view: { preview_target: target, preview_lock: null, preview_width: 360, phone: false } as unknown as ViewState, send: () => {}, load: async () => ({ kind: "text" as const, text: "contents" }), resolve: (u: string) => u });
    const { rerender } = render(Preview, props(dir));
    expect(screen.getByText("Folder · 1 Entry · 2.0 KiB")).toBeTruthy();
    await rerender(props(file));
    await waitFor(() => expect(screen.getByText("contents")).toBeTruthy());
  });

  it("shows the folder summary in German", async () => {
    setLanguage("de");
    show({ kind: "folder", entry_count: 3, folder_size: 2048 });
    await waitFor(() => expect(screen.getByText(/^Ordner · 3 Einträge · 2[.,]0 KiB$/)).toBeTruthy());
  });

  it("says why there is no preview", async () => {
    show({ kind: "none", reason: "archive_encrypted" });
    await waitFor(() => expect(screen.getByText(/encrypted/)).toBeTruthy());
    cleanup();
    show({ kind: "none", reason: "no_content_permission" });
    await waitFor(() => expect(screen.getByText(/No content Permission/)).toBeTruthy());
    cleanup();
    show({ kind: "none", reason: "not_found" });
    await waitFor(() => expect(screen.getByText(/Index is out of date/)).toBeTruthy());
  });

  it("says when to try again after too many requests, in the language in use", async () => {
    show({ kind: "none", reason: "rate_limited", retry_after: 7 });
    await waitFor(() => expect(screen.getByText("Too many requests, try again in 7 s")).toBeTruthy());
    cleanup();
    setLanguage("de");
    try {
      show({ kind: "none", reason: "rate_limited", retry_after: 7 });
      await waitFor(() => expect(screen.getByText("Zu viele Anfragen, versuche es in 7 s erneut")).toBeTruthy());
    } finally {
      setLanguage("en");
    }
  });

  it("offers Download with download=1 for a file, not for a folder", async () => {
    const { container } = show({ kind: "text", text: "x", truncated: false });
    await waitFor(() => expect(container.querySelector("a[download]")).not.toBeNull());
    expect(container.querySelector("a[download]")!.getAttribute("href")).toBe(
      "http://server/base/api/v1/databases/main/content?path=%2Fpub%2Fa%20b.txt&download=1",
    );
    cleanup();
    const folder = show({ kind: "folder", entry_count: 0, folder_size: 0 });
    await waitFor(() => expect(screen.getByText(/^Folder/)).toBeTruthy());
    expect(screen.getByText("A folder cannot be downloaded")).toBeTruthy();
    expect(folder.container.querySelector("a[download]")).toBeNull();
  });
});

describe("the Preview's actions", () => {
  const withLink = { ...row, has_web_link: true } as unknown as Row;
  const OPEN = [{ action: "OpenWebLink", enabled: true }];

  it("are one column of buttons of the same width and height, each with an icon", async () => {
    const style = document.createElement("style");
    style.textContent = readFileSync(join(process.cwd(), "src/app.css"), "utf8");
    document.head.appendChild(style);
    const view = { preview_target: withLink, preview_lock: null, actions: OPEN, preview_width: 360, phone: false } as unknown as ViewState;
    const sent: unknown[] = [];
    const { container } = render(Preview, { view, send: (e: unknown) => void sent.push(e), load: async () => ({ kind: "text", text: "x" }), resolve: (u: string) => u });
    await waitFor(() => expect(container.querySelector("a[download]")).not.toBeNull());
    const actions = container.querySelector<HTMLElement>(".preview-actions")!;
    expect(getComputedStyle(actions).flexDirection).toBe("column");
    const items = [...actions.children] as HTMLElement[];
    expect(items.map((i) => i.textContent?.trim())).toEqual(["⬇Download", "↗Open in browser"]);
    expect(new Set(items.map((i) => getComputedStyle(i).width)).size).toBe(1);
    expect(new Set(items.map((i) => getComputedStyle(i).height)).size).toBe(1);
    expect(getComputedStyle(items[0]!).height).toMatch(/^\d+px$/);
    for (const item of items) expect(item.querySelector(".icon")).not.toBeNull();
    // Open in browser is the model's action, not a link of the page's own
    items[1]!.click();
    expect(sent).toEqual([{ ActionInvoked: "OpenWebLink" }]);
    style.remove();
  });

  it("offers Open in browser only while the model offers it", async () => {
    const view = { preview_target: withLink, preview_lock: null, actions: [], preview_width: 360, phone: false } as unknown as ViewState;
    const { container } = render(Preview, { view, send: () => {}, load: async () => ({ kind: "text", text: "x" }), resolve: (u: string) => u });
    await waitFor(() => expect(container.querySelector("a[download]")).not.toBeNull());
    expect(container.querySelector(".preview-web-link")).toBeNull();
  });

  it("offers Copy web link beside Open in browser, as the model's CopyWebLink action", async () => {
    const actions = [{ action: "OpenWebLink", enabled: true }, { action: "CopyWebLink", enabled: true }];
    const view = { preview_target: withLink, preview_lock: null, actions, preview_width: 360, phone: false } as unknown as ViewState;
    const sent: unknown[] = [];
    const { container } = render(Preview, { view, send: (e: unknown) => void sent.push(e), load: async () => ({ kind: "text", text: "x" }), resolve: (u: string) => u });
    await waitFor(() => expect(container.querySelector(".preview-web-link")).not.toBeNull());
    screen.getByRole("button", { name: /Copy web link/ }).click();
    expect(sent).toEqual([{ ActionInvoked: "CopyWebLink" }]);
  });

  it("offers Copy web link only while the model offers it", async () => {
    const actions = [{ action: "OpenWebLink", enabled: true }];
    const view = { preview_target: withLink, preview_lock: null, actions, preview_width: 360, phone: false } as unknown as ViewState;
    const { container } = render(Preview, { view, send: () => {}, load: async () => ({ kind: "text", text: "x" }), resolve: (u: string) => u });
    await waitFor(() => expect(container.querySelector(".preview-web-link")).not.toBeNull());
    expect(screen.queryByRole("button", { name: /Copy web link/ })).toBeNull();
  });

  it("offers the Web folder link buttons as the model's actions, only for a Hit with the field", async () => {
    const actions = [
      { action: "OpenWebFolderLink", enabled: true },
      { action: "CopyWebFolderLink", enabled: true },
    ];
    const withFolder = { ...row, has_web_folder_link: true } as unknown as Row;
    const sent: unknown[] = [];
    const view = { preview_target: withFolder, preview_lock: null, actions, preview_width: 360, phone: false } as unknown as ViewState;
    const { container } = render(Preview, { view, send: (e: unknown) => void sent.push(e), load: async () => ({ kind: "text", text: "x" }), resolve: (u: string) => u });
    await waitFor(() => expect(container.querySelector(".preview-web-folder-link")).not.toBeNull());
    screen.getByRole("button", { name: /Open web folder/ }).click();
    screen.getByRole("button", { name: /Copy web folder link/ }).click();
    expect(sent).toEqual([{ ActionInvoked: "OpenWebFolderLink" }, { ActionInvoked: "CopyWebFolderLink" }]);
    cleanup();

    const plain = { preview_target: row, preview_lock: null, actions, preview_width: 360, phone: false } as unknown as ViewState;
    const again = render(Preview, { view: plain, send: () => {}, load: async () => ({ kind: "text", text: "x" }), resolve: (u: string) => u });
    await waitFor(() => expect(again.container.querySelector("a[download]")).not.toBeNull());
    expect(again.container.querySelector(".preview-web-folder-link")).toBeNull();
    expect(again.container.querySelector(".preview-copy-web-folder-link")).toBeNull();
  });
});
