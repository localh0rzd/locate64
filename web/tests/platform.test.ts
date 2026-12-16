import { describe, expect, it } from "vitest";
import { apiUrl, routeOf, serverKey } from "../src/lib/base";
import { buildPlatform, buildSettingsPlatform, canSearchLocally, isMetered, languageFromTag } from "../src/lib/platform";

describe("buildPlatform", () => {
  it("is a web platform without local search, with the browser's inputs", () => {
    const platform = buildPlatform({
      navigator: { language: "de-AT", connection: { saveData: false, effectiveType: "4g" } },
      timeZone: "Europe/Berlin",
      serverName: "Home",
      contentPermission: true,
    });
    expect(platform).toEqual({
      web: true,
      local_search: false,
      content_permission: true,
      metered_connection: false,
      phone: false,
      server_name: "Home",
      language: "de",
      time_zone: "Europe/Berlin",
    });
  });

  it("tells the model the viewer is the Guest, and says nothing for a User", () => {
    const inputs = { navigator: {}, timeZone: null, serverName: null, contentPermission: true };
    expect(buildPlatform({ ...inputs, viewer: "guest" }).viewer).toBe("guest");
    expect(buildPlatform({ ...inputs, viewer: "user" })).not.toHaveProperty("viewer");
    expect(buildSettingsPlatform({ navigator: {}, server: "https://h", admin: false, viewer: "guest" }).viewer).toBe("guest");
  });

  it("tells the model who is signed in, and the provider account of an admin-group sign-in", () => {
    const inputs = { navigator: {}, timeZone: null, serverName: null, contentPermission: true };
    expect(buildPlatform(inputs)).not.toHaveProperty("user");
    expect(buildPlatform({ ...inputs, user: "admin", oidcAccount: "a" })).toMatchObject({ user: "admin", oidc_account: "a" });
    expect(buildPlatform({ ...inputs, user: "a" })).not.toHaveProperty("oidc_account");
  });

  it("passes a phone screen on to the model", () => {
    const p = buildPlatform({ navigator: {}, timeZone: null, serverName: null, contentPermission: true, phone: true });
    expect(p.phone).toBe(true);
  });

  it("turns local search on only when the page says the browser can do it", () => {
    const inputs = { navigator: {}, timeZone: null, serverName: null, contentPermission: true };
    expect(buildPlatform({ ...inputs, localSearch: true }).local_search).toBe(true);
    expect(buildPlatform({ ...inputs, localSearch: false }).local_search).toBe(false);
  });

  it("can search locally only with a Worker, OPFS and WebAssembly", () => {
    const opfs = { getDirectory: async () => ({}) };
    expect(canSearchLocally({ Worker: class {}, WebAssembly: {}, storage: opfs })).toBe(true);
    expect(canSearchLocally({ WebAssembly: {}, storage: opfs })).toBe(false);
    expect(canSearchLocally({ Worker: class {}, storage: opfs })).toBe(false);
    expect(canSearchLocally({ Worker: class {}, WebAssembly: {}, storage: {} })).toBe(false);
    expect(canSearchLocally({ Worker: class {}, WebAssembly: {} })).toBe(false);
  });

  it("falls back to English for languages without a catalog", () => {
    expect(languageFromTag("fr-FR")).toBe("en");
    expect(languageFromTag(undefined)).toBe("en");
  });

  it("prefers a language the User chose", () => {
    const p = buildPlatform({ navigator: { language: "en-US" }, timeZone: null, serverName: null, contentPermission: false, chosenLanguage: "de" });
    expect(p.language).toBe("de");
  });

  it("treats Data Saver and 2G and 3G connections as metered, and a missing API as not", () => {
    expect(isMetered({ connection: { saveData: true } })).toBe(true);
    expect(isMetered({ connection: { effectiveType: "2g" } })).toBe(true);
    expect(isMetered({ connection: { effectiveType: "slow-2g" } })).toBe(true);
    expect(isMetered({ connection: { effectiveType: "3g" } })).toBe(true);
    expect(isMetered({ connection: { effectiveType: "4g" } })).toBe(false);
    expect(isMetered({ connection: { saveData: false, effectiveType: "4g" } })).toBe(false);
    expect(isMetered({})).toBe(false);
  });
});

describe("base href", () => {
  it("resolves API paths against the base, not the page", () => {
    expect(apiUrl("https://h.example/locate64/", "api/v1/search")).toBe("https://h.example/locate64/api/v1/search");
    expect(apiUrl("https://h.example/", "api/v1/search")).toBe("https://h.example/api/v1/search");
  });

  it("names the Server by origin and base path", () => {
    expect(serverKey("https://h.example/locate64/")).toBe("https://h.example/locate64");
    expect(serverKey("https://h.example/")).toBe("https://h.example");
  });

  it("finds the client route below the base", () => {
    expect(routeOf("https://h.example/locate64/", { pathname: "/locate64/sign-in-link-invalid" })).toBe("sign-in-link-invalid");
    expect(routeOf("https://h.example/", { pathname: "/" })).toBe("");
  });
});

describe("buildSettingsPlatform", () => {
  it("is the web platform of the Server the page belongs to, with the browser's language", () => {
    expect(buildSettingsPlatform({ navigator: { language: "de-AT" }, server: "https://h/locate64", admin: false })).toEqual({
      web: true,
      local_search: false,
      remap_servers: ["https://h/locate64"],
      os_language: "de-AT",
      admin_servers: [],
    });
    expect(buildSettingsPlatform({ navigator: {}, server: "https://h", admin: true })).toMatchObject({ os_language: null, admin_servers: ["https://h"] });
  });

  it("turns local_search on with the search window's answer, so the page has the Search locally section", () => {
    const inputs = { navigator: {}, server: "https://h", admin: false };
    expect(buildSettingsPlatform({ ...inputs, localSearch: true }).local_search).toBe(true);
    expect(buildSettingsPlatform({ ...inputs, localSearch: false }).local_search).toBe(false);
  });
});
