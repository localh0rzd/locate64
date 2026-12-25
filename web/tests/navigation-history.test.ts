import { describe, expect, it } from "vitest";
import { NavigationHistory, entryRestorable } from "../src/lib/navigation-history";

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
      forward() {
        calls.push("forward");
      },
    },
  };
  return { env, calls };
}

describe("stepping through the Navigation history", () => {
  it("pushes an entry that records depth, principal and the entry below, flushing first", () => {
    const { env, calls } = fake({ depth: 0, principal: alice, below: null });
    const navigation = new NavigationHistory(env);
    const result = navigation.step(1, "q=a", alice, () => calls.push("flush"));
    expect(result).toBe("pushed");
    expect(calls).toEqual(["flush", "push /#q=a"]);
    expect(env.history.state).toEqual({ depth: 1, principal: alice, below: 0 });
  });

  it("does nothing at an equal depth", () => {
    const { env, calls } = fake({ depth: 1, principal: alice, below: 0 });
    expect(new NavigationHistory(env).step(1, "q=a", alice, () => {})).toBe("same");
    expect(calls).toEqual([]);
  });

  it("goes back when the entry below has the new depth, and expects its popstate", () => {
    const { env, calls } = fake({ depth: 2, principal: alice, below: 1 });
    const navigation = new NavigationHistory(env);
    expect(navigation.step(1, "q=a", alice, () => calls.push("flush"))).toBe("back");
    expect(calls).toEqual(["flush", "back"]); // the pending hash write goes out before the entry is left
    expect(navigation.step(1, "q=a", alice, () => {})).toBe("same"); // views before the popstate
    expect(calls).toEqual(["flush", "back"]);
    expect(navigation.takeOwnBack()).toBe(true);
    expect(navigation.takeOwnBack()).toBe(false);
  });

  it("updates the current entry when shallower and nothing below matches, keeping other state", () => {
    const { env, calls } = fake({ depth: 1, principal: alice, below: null, settingsOverSearch: true });
    expect(new NavigationHistory(env).step(0, "", alice, () => {})).toBe("updated");
    expect(calls).toEqual(["replace /"]);
    expect(env.history.state).toEqual({ depth: 0, principal: alice, below: null, settingsOverSearch: true });
  });

  it("adopts an entry without a record: no push, depth and principal recorded", () => {
    const { env, calls } = fake(null);
    expect(new NavigationHistory(env).step(2, "q=a&viewer=1", alice, () => {})).toBe("updated");
    expect(calls).toEqual(["replace /"]);
    expect(env.history.state).toEqual({ depth: 2, principal: alice, below: null });
  });

  it("marks the Settings dialog's entry on top of the search window's, and expects an own back when told", () => {
    const { env, calls } = fake({ depth: 1, principal: alice, below: 0 });
    const navigation = new NavigationHistory(env);
    expect(navigation.isSettingsOverSearch()).toBe(false);
    navigation.pushSettings("/settings#q=a");
    expect(calls).toEqual(["push /settings#q=a"]);
    expect(env.history.state).toEqual({ depth: 1, principal: alice, below: 0, settingsOverSearch: true });
    expect(navigation.isSettingsOverSearch()).toBe(true);
    navigation.goBack(() => calls.push("flush"));
    expect(calls.slice(-2)).toEqual(["flush", "back"]);
    expect(navigation.takeOwnBack()).toBe(true);
  });

  it("knows the Settings dialog's entry although it never recorded a depth", () => {
    const { env } = fake({ settingsOverSearch: true });
    expect(new NavigationHistory(env).isSettingsOverSearch()).toBe(true);
  });

  it("returns forward to a Settings entry pushed over the search window, without stepping the window meanwhile", () => {
    const { env, calls } = fake({ depth: 0, principal: alice, below: null });
    const navigation = new NavigationHistory(env);
    navigation.pushSettings("/settings");
    env.history.state = { depth: 0, principal: alice, below: null }; // Back reached the search window's entry
    navigation.returnToSettings();
    expect(calls.at(-1)).toBe("forward");
    expect(navigation.step(1, "q=a", alice, () => {})).toBe("same");
    navigation.endReturn();
    expect(navigation.returningToSettings).toBe(false);
    navigation.leaveSettings();
    expect(calls.at(-1)).toBe("back");
    expect(navigation.takeOwnBack()).toBe(true);
  });

  it("returns back to a Settings entry that has no search window below it", () => {
    const { env, calls } = fake({});
    const navigation = new NavigationHistory(env);
    navigation.rememberSettingsEntry();
    navigation.returnToSettings();
    expect(calls).toEqual(["back"]);
    navigation.endReturn();
    navigation.leaveSettings();
    expect(calls).toEqual(["back", "forward"]);
  });

  it("adopt records the window's depth under its principal without touching the address", () => {
    const { env, calls } = fake({ depth: 1, principal: bob, below: 0 });
    new NavigationHistory(env).adopt(2, alice);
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
