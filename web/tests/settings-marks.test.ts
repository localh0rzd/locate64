import { fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { describe, expect, it, vi } from "vitest";
import SaveMark from "../src/components/SaveMark.svelte";
import { SAVE_MARKS, SavedTracker } from "../src/lib/save-marks.svelte";
import { built, json, openSettings, settle, type Request, type Route } from "./settings-support";

const marks = () => [...document.querySelectorAll(".save-mark")].map((e) => e.textContent!.trim()).filter(Boolean);
const announced = () => document.querySelector(".save-announcer")!.textContent;
const limit = () => screen.getByLabelText("Entries to keep");
const nav = (name: string) => fireEvent.click(within(screen.getByRole("navigation", { name: "Settings categories" })).getByRole("button", { name }));

describe("the Saved marks' bookkeeping", () => {
  const saved = (seq: number) => ({ state: "saved" as const, seq });

  it("shows only a save newer than every one it has seen in any view", () => {
    const tracker = new SavedTracker();
    tracker.observe({ theme: saved(5) });
    tracker.observe({ theme: saved(5), language: saved(3), "history-limit": saved(6) });
    expect(Object.keys(tracker.shown).sort()).toEqual(["history-limit", "theme"]);
    tracker.close();
  });
});

describe("a Saved mark's control", () => {
  it("shows the save it is drawn with, not one from before it was drawn", () => {
    vi.useFakeTimers();
    const tracker = new SavedTracker();
    const mark = { state: "saved" as const, seq: 1 };
    tracker.observe({ theme: mark });
    const draw = () => render(SaveMark, { props: { parts: ["theme"] }, context: new Map([[SAVE_MARKS, { tracker, of: () => mark }]]) }).container.textContent!.trim();
    expect(draw()).toBe("✓ Saved");
    vi.advanceTimersByTime(300);
    expect(draw()).toBe("");
    tracker.close();
    vi.useRealTimers();
  });
});

describe.skipIf(!built)("the Saved and Saving marks", () => {
  it("shows Saved next to a committed field, says it once politely, and takes it away after about 2 s", async () => {
    await openSettings({ admin: false, route: () => json([]) });
    expect(marks()).toEqual([]);
    await fireEvent.input(limit(), { target: { value: "77" } });
    await fireEvent.change(limit());
    await settle();
    expect(marks()).toEqual(["✓ Saved"]);
    expect(document.querySelector(".save-announcer")!.getAttribute("aria-live")).toBe("polite");
    expect(announced()).toBe("Saved");
    await waitFor(() => expect(marks()).toEqual([]), { timeout: 3000 });
    await waitFor(() => expect(announced()).toBe(""));
  });

  it("does not show a save again when its control is drawn again", async () => {
    await openSettings({ admin: false, route: () => json([]) });
    await fireEvent.change(screen.getByLabelText("Theme"), { target: { value: "Dark" } });
    await settle();
    expect(marks()).toEqual(["✓ Saved"]);
    await nav("Account");
    await settle();
    await nav("General");
    await settle();
    expect(marks()).toEqual([]);
  });

  it("shows Saving while a Server's answer is out, and Saved once it is in", async () => {
    let answer = () => {};
    const route: Route = (r: Request) => {
      if (r.path === "api/v1/users") return json([{ name: "alice", is_admin: false, disabled: false, managed: {} }]);
      if (r.path === "api/v1/users/alice" && r.method === "PATCH") return new Promise((done) => (answer = () => done({ status: 204 })));
      return undefined;
    };
    await openSettings({ admin: true, category: "Server", route });
    await fireEvent.click(screen.getByRole("button", { name: "Disable" }));
    await settle();
    expect(marks()).toEqual(["Saving…"]);
    answer();
    await settle();
    expect(marks()).toEqual(["✓ Saved"]);
  });
});
