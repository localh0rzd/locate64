import { describe, expect, it } from "vitest";
import { clearLoginStarted, loginRecentlyStarted, markLoginStarted, oidcLoginUrl, signInEntry, signInErrorOf, ssoMessageId } from "../src/lib/oidc-sign-in";

const base = "https://files.example.test/l64/";

describe("OIDC login address", () => {
  it("returns to the current path, query and hash below the base", () => {
    const url = oidcLoginUrl(base, { pathname: "/l64/open", search: "?db=media&path=%2Fa.jpg", hash: "#x" });
    expect(url).toBe("https://files.example.test/l64/api/v1/oidc/login?return=" + encodeURIComponent("/open?db=media&path=%2Fa.jpg#x"));
  });

  it("returns to the root at the base itself", () => {
    expect(oidcLoginUrl("https://h.test/", { pathname: "/", search: "", hash: "" })).toBe("https://h.test/api/v1/oidc/login?return=%2F");
  });

  it("keeps the return a local path the Server accepts: no @, and short enough", () => {
    const at = oidcLoginUrl("https://h.test/", { pathname: "/open", search: "?path=a@b", hash: "" });
    expect(new URL(at).searchParams.get("return")).toBe("/open?path=a%40b");
    const long = oidcLoginUrl("https://h.test/", { pathname: "/open", search: "?" + "a".repeat(600), hash: "#h" });
    expect(new URL(long).searchParams.get("return")).toBe("/open");
  });

  it("drops the sign-in parameters from the return", () => {
    const url = oidcLoginUrl("https://h.test/", { pathname: "/", search: "?sign-in-error=oidc_denied&q=1", hash: "" });
    expect(new URL(url).searchParams.get("return")).toBe("/?q=1");
  });
});

describe("what the sign-in page shows", () => {
  const o = { setupRequired: false, oidc: true, search: "", holdRedirect: false };
  it("redirects with OIDC on", () => expect(signInEntry(o)).toBe("redirect"));
  it("shows the form without OIDC", () => expect(signInEntry({ ...o, oidc: false })).toBe("form"));
  it("shows setup first", () => expect(signInEntry({ ...o, setupRequired: true })).toBe("setup"));
  it("shows the form for ?sign-in=password", () => expect(signInEntry({ ...o, search: "?sign-in=password" })).toBe("form"));
  it("shows the button after a sign-out or an error", () => {
    expect(signInEntry({ ...o, holdRedirect: true })).toBe("button");
    expect(signInEntry({ ...o, oidc: false, holdRedirect: true })).toBe("form");
    expect(signInEntry({ ...o, holdRedirect: true, search: "?sign-in=password" })).toBe("form");
  });
});

describe("sign-in-error", () => {
  it("reads the code and gives the address without it", () => {
    expect(signInErrorOf("?sign-in-error=oidc_denied&x=1")).toEqual({ code: "oidc_denied", search: "?x=1" });
    expect(signInErrorOf("?sign-in-error=oidc_denied")).toEqual({ code: "oidc_denied", search: "" });
    expect(signInErrorOf("?x=1")).toBeNull();
    expect(signInErrorOf("?sign-in-error=%")).toEqual({ code: "%", search: "" });
  });
});

describe("messages for a sign-in error", () => {
  it("gives every code, even a hostile one, a message", () => {
    expect(ssoMessageId("oidc_denied")).toBe("ui-sso-denied");
    for (const hostile of ["__proto__", "constructor", "toString", "nope"]) expect(ssoMessageId(hostile)).toBe("ui-sso-failed");
  });
});

describe("the login-started marker", () => {
  const store = () => {
    const m = new Map<string, string>();
    return { setItem: (k: string, v: string) => void m.set(k, v), getItem: (k: string) => m.get(k) ?? null, removeItem: (k: string) => void m.delete(k) };
  };
  it("is fresh for under a minute and can be cleared", () => {
    const s = store();
    expect(loginRecentlyStarted(s, 1_000_000)).toBe(false);
    markLoginStarted(s, 1_000_000);
    expect(loginRecentlyStarted(s, 1_030_000)).toBe(true);
    expect(loginRecentlyStarted(s, 1_060_000)).toBe(false);
    clearLoginStarted(s);
    expect(loginRecentlyStarted(s, 1_030_000)).toBe(false);
  });
});
