import { describe, expect, it } from "vitest";
import { formatDate, formatTime, highlight } from "../src/lib/format";
import { catalogs, render, text } from "../src/lib/messages";

describe("messages", () => {
  it("renders a model message with its arguments", () => {
    expect(render("en", { id: "status-hit-count", args: { count: 1234 } })).toBe("1,234 Hits");
    expect(render("en", { id: "status-selection", args: { count: 2, size_text: "1.4 MiB" } })).toBe("2 selected, 1.4 MiB");
    expect(render("en", { id: "notice-no-hits", args: { sources: ["Media", "Docs"] } })).toBe("No Hits in Media, Docs");
    expect(render("en", { id: "sidebar-last-synced", args: { age: 2, age_unit: "hours" } })).toBe("synced 2 h ago");
  });

  it("uses German where the catalog has it, English then the id otherwise", () => {
    expect(text("de", "status-hit-count", { count: 3 })).toBe("3 Treffer");
    expect(text("de", "cheat-ext")).toBe("Dateiendung");
    expect(text("en", "no-such-message")).toBe("no-such-message");
  });

  it("picks singular and plural by the number, in each language", () => {
    expect(text("en", "status-hit-count", { count: 1 })).toBe("1 Hit");
    expect(text("en", "status-hit-count", { count: 2 })).toBe("2 Hits");
    expect(text("en", "warning-sources-unreachable", { count: 1 })).toBe("1 Source unreachable");
    expect(text("en", "warning-sources-unreachable", { count: 3 })).toBe("3 Sources unreachable");
    expect(text("de", "warning-sources-unreachable", { count: 1 })).toBe("1 Quelle nicht erreichbar");
    expect(text("de", "warning-sources-unreachable", { count: 2 })).toBe("2 Quellen nicht erreichbar");
  });

  it("formats an argument by what the catalog says, not by its name", () => {
    expect(text("en", "status-selection", { count: 1, size_text: "2.0 KiB" })).toBe("1 selected, 2.0 KiB");
    // a number is a plain number whatever it is called
    expect(text("en", "update-compact-estimate", { percent: 40, entries: 1500 })).toBe("40% (1,500 Entries)");
  });

  it("has German text for every English message, with the same placeholders", () => {
    const placeholders = (e: unknown) =>
      JSON.stringify(
        [...JSON.stringify(e).matchAll(/\{(\w+)(?:\|\w+)?\}/g)].map((m) => m[1]).sort().filter((v, i, a) => a.indexOf(v) === i),
      );
    for (const [id, entry] of Object.entries(catalogs.en)) {
      expect(catalogs.de[id], `de is missing ${id}`).toBeDefined();
      expect(placeholders(catalogs.de[id]), id).toBe(placeholders(entry));
    }
  });
});

describe("formatDate", () => {
  it("uses Intl for the page language", () => {
    const secs = Date.UTC(2024, 4, 3, 12, 0) / 1000;
    expect(formatDate("en", secs)).toBe(new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short" }).format(new Date(secs * 1000)));
    expect(formatDate("de", secs)).toContain("2024");
    expect(formatDate("de", secs)).not.toBe(formatDate("en", secs));
  });
});

describe("highlight", () => {
  it("marks the model's byte ranges, also after multi-byte characters", () => {
    expect(highlight("abcdef", [[1, 3]])).toEqual([
      { text: "a", match: false },
      { text: "bc", match: true },
      { text: "def", match: false },
    ]);
    // "é" is two bytes: the range [2, 3] is the "b"
    expect(highlight("éb!", [[2, 3]])).toEqual([
      { text: "é", match: false },
      { text: "b", match: true },
      { text: "!", match: false },
    ]);
    expect(highlight("abc", [])).toEqual([{ text: "abc", match: false }]);
  });
});

describe("the model's Update value messages", () => {
  it("formats sizes and durations as the model's own texts do", async () => {
    const { text } = await import("../src/lib/messages");
    expect(text("en", "update-value-size", { bytes: 512 })).toBe("512 B");
    expect(text("en", "update-value-size", { bytes: 1536 })).toBe("1.5 KiB");
    expect(text("de", "update-value-size", { bytes: 1536 })).toBe("1,5 KiB");
    expect(text("en", "update-value-duration", { seconds: 42 })).toBe("42 s");
    expect(text("en", "update-value-duration", { seconds: 185 })).toBe("3 min 05 s");
    expect(text("en", "update-value-approx-duration", { seconds: 3720 })).toBe("≈1 h 02 min");
  });
});

describe("formatTime", () => {
  it("writes the time of day in the page language", () => {
    const secs = new Date(2026, 11, 15, 14, 3, 5).getTime() / 1000;
    expect(formatTime("en", secs)).toMatch(/^2:03:05\sPM$/);
    expect(formatTime("de", secs)).toBe("14:03:05");
  });
});
