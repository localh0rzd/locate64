import { describe, expect, it } from "vitest";
import { NavigationSteps, entryRestorable } from "../src/lib/navigation-steps";

const alice = { viewer: "user", username: "alice" };
const bob = { viewer: "user", username: "bob" };

/** A `history` that records its calls; `state` is the current entry's. */
function fake(state: unknown = null) {
  const calls: string[] = [];
  const env = {
    location: { pathname: "/", search: "", hash: "" },
    history: {
      state,
      pushState(s: unknown, _t: string, url: string) {
        calls.push("push " + url);
        env.history.state = s;
      },
      replaceState(s: unknown, _t: string, url: string) {
        calls.push("replace " + url);
        env.history.state = s;
      },
      back() {
        calls.push("back");
      },
    },
  };
  return { env, calls };
}

describe("stepping through the Navigation history", () => {
  it("pushes an entry that records depth, principal and the entry below, flushing first", () => {
    const { env, calls } = fake({ depth: 0, principal: alice, below: null });
    const steps = new NavigationSteps(env);
    const result = steps.step(1, "q=a", alice, () => calls.push("flush"));
    expect(result).toBe("pushed");
    expect(calls).toEqual(["flush", "push /#q=a"]);
    expect(env.history.state).toEqual({ depth: 1, principal: alice, below: 0 });
  });

  it("does nothing at an equal depth", () => {
    const { env, calls } = fake({ depth: 1, principal: alice, below: 0 });
    expect(new NavigationSteps(env).step(1, "q=a", alice, () => {})).toBe("same");
    expect(calls).toEqual([]);
  });

  it("goes back when the entry below has the new depth, and expects its popstate", () => {
    const { env, calls } = fake({ depth: 2, principal: alice, below: 1 });
    const steps = new NavigationSteps(env);
    expect(steps.step(1, "q=a", alice, () => {})).toBe("back");
    expect(calls).toEqual(["back"]);
    expect(steps.step(1, "q=a", alice, () => {})).toBe("same"); // views before the popstate
    expect(calls).toEqual(["back"]);
    expect(steps.takeOwnBack()).toBe(true);
    expect(steps.takeOwnBack()).toBe(false);
  });

  it("updates the current entry when shallower and nothing below matches, keeping other state", () => {
    const { env, calls } = fake({ depth: 1, principal: alice, below: null, settingsOverSearch: true });
    expect(new NavigationSteps(env).step(0, "", alice, () => {})).toBe("updated");
    expect(calls).toEqual(["replace /"]);
    expect(env.history.state).toEqual({ depth: 0, principal: alice, below: null, settingsOverSearch: true });
  });

  it("adopts an entry without a record: no push, depth and principal recorded", () => {
    const { env, calls } = fake(null);
    expect(new NavigationSteps(env).step(2, "q=a&viewer=1", alice, () => {})).toBe("updated");
    expect(calls).toEqual(["replace /"]);
    expect(env.history.state).toEqual({ depth: 2, principal: alice, below: null });
  });

  it("adopt records the window's depth under its principal without touching the address", () => {
    const { env, calls } = fake({ depth: 1, principal: bob, below: 0 });
    new NavigationSteps(env).adopt(2, alice);
    expect(env.history.state).toEqual({ depth: 2, principal: alice, below: 0 });
    expect(calls[0]).toMatch(/^replace /);
  });
});

describe("which entries restore", () => {
  it("restores an entry of the signed-in principal, or one with no principal", () => {
    expect(entryRestorable({ depth: 1, principal: alice, below: 0 }, "q=a", alice)).toBe(true);
    expect(entryRestorable(null, "q=a", alice)).toBe(true);
    expect(entryRestorable({}, "q=a", alice)).toBe(true);
  });
  it("refuses another principal's entry", () => {
    expect(entryRestorable({ depth: 1, principal: bob, below: 0 }, "q=a", alice)).toBe(false);
    expect(entryRestorable({ depth: 1, principal: { viewer: "guest", username: null }, below: 0 }, "", alice)).toBe(false);
  });
  it("refuses any hash while signed out", () => {
    expect(entryRestorable(null, "q=a", null)).toBe(false);
    expect(entryRestorable(null, "", null)).toBe(true);
  });
});
