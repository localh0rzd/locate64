import { describe, expect, it } from "vitest";
import { HashWriter, joinFragments, restorableFragment } from "../src/lib/window-hash";

function env(hash = "") {
  const calls: string[] = [];
  const timers = new Map<number, () => void>();
  let next = 1;
  const loc = { pathname: "/app/", search: "?x=1", hash };
  const e = {
    location: loc,
    history: {
      state: { keep: true } as unknown,
      replaceState(_s: unknown, _t: string, url: string) {
        calls.push(url);
        loc.hash = url.includes("#") ? url.slice(url.indexOf("#")) : "";
      },
    },
    setTimeout: (fn: () => void) => (timers.set(next, fn), next++),
    clearTimeout: (h: number) => void timers.delete(h),
  };
  const fire = () => {
    const all = [...timers.values()];
    timers.clear();
    all.forEach((f) => f());
  };
  return { e, calls, fire, timers, loc };
}

describe("joinFragments", () => {
  it("joins the non-empty parts with &", () => {
    expect(joinFragments("q=a", "cat=Account")).toBe("q=a&cat=Account");
    expect(joinFragments("", "cat=Account")).toBe("cat=Account");
    expect(joinFragments("q=a", "")).toBe("q=a");
    expect(joinFragments("", "")).toBe("");
  });
});

describe("restorableFragment", () => {
  it("reads the hash on the root and settings routes only", () => {
    expect(restorableFragment("", "#q=a")).toBe("q=a");
    expect(restorableFragment("settings", "#cat=Account")).toBe("cat=Account");
    expect(restorableFragment("open", "#q=a")).toBe("");
    expect(restorableFragment("", "")).toBe("");
    expect(restorableFragment("", "#")).toBe("");
  });
});

describe("HashWriter", () => {
  it("writes once after a quiet moment, keeping path and search, with replaceState", () => {
    const { e, calls, fire } = env();
    const w = new HashWriter(e);
    w.update("q=a");
    w.update("q=ab");
    w.update("q=abc");
    expect(calls).toEqual([]);
    fire();
    expect(calls).toEqual(["/app/?x=1#q=abc"]);
  });

  it("writes nothing when the hash already is the fragment, and drops a pending write that became moot", () => {
    const { e, calls, fire } = env("#q=a");
    const w = new HashWriter(e);
    w.update("q=a");
    fire();
    w.update("q=b");
    w.update("q=a");
    fire();
    expect(calls).toEqual([]);
  });

  it("removes the hash for an empty fragment", () => {
    const { e, calls, fire } = env("#q=a");
    const w = new HashWriter(e);
    w.update("");
    fire();
    expect(calls).toEqual(["/app/?x=1"]);
  });

  it("cancel drops a pending write", () => {
    const { e, calls, fire } = env();
    const w = new HashWriter(e);
    w.update("q=a");
    w.cancel();
    fire();
    expect(calls).toEqual([]);
  });

  it("flush writes at once", () => {
    const { e, calls } = env();
    const w = new HashWriter(e);
    w.update("q=a");
    w.flush();
    expect(calls).toEqual(["/app/?x=1#q=a"]);
  });

  it("does not postpone the write when views repeat the same fragment", () => {
    const { e, calls, fire, timers } = env();
    const w = new HashWriter(e);
    w.update("q=a");
    const [first] = [...timers.keys()];
    w.update("q=a");
    w.update("q=a");
    expect([...timers.keys()]).toEqual([first]);
    fire();
    expect(calls).toEqual(["/app/?x=1#q=a"]);
  });
});
