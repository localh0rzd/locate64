import { afterEach, describe, expect, it, vi } from "vitest";
import { copyText } from "../src/lib/clipboard";

afterEach(() => {
  delete (navigator as any).clipboard;
  delete (document as any).execCommand;
});

function stubExec(result: boolean | Error) {
  const seen: string[] = [];
  (document as any).execCommand = vi.fn((cmd: string) => {
    const ta = document.querySelector("textarea");
    seen.push(`${cmd}:${ta?.value}`);
    if (result instanceof Error) throw result;
    return result;
  });
  return seen;
}

describe("copyText", () => {
  it("uses navigator.clipboard when it works", async () => {
    const written: string[] = [];
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (t: string) => void written.push(t) } });
    const seen = stubExec(true);
    expect(await copyText("a")).toBe(true);
    expect(written).toEqual(["a"]);
    expect(seen).toEqual([]);
  });

  it("falls back to a hidden textarea and execCommand when navigator.clipboard is missing", async () => {
    const seen = stubExec(true);
    expect(await copyText("/pics/Beach.jpg")).toBe(true);
    expect(seen).toEqual(["copy:/pics/Beach.jpg"]);
    expect(document.querySelector("textarea")).toBeNull();
  });

  it("falls back when navigator.clipboard rejects", async () => {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async () => Promise.reject(new Error("denied")) } });
    const seen = stubExec(true);
    expect(await copyText("x")).toBe(true);
    expect(seen).toEqual(["copy:x"]);
  });

  it("reports failure when the fallback is refused or throws, and cleans up", async () => {
    stubExec(false);
    expect(await copyText("x")).toBe(false);
    stubExec(new Error("no"));
    expect(await copyText("x")).toBe(false);
    expect(document.querySelector("textarea")).toBeNull();
  });
});
