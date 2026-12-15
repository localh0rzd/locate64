import { screen, waitFor, within } from "@testing-library/svelte";
import { describe, expect, it } from "vitest";
import { formatTime } from "../src/lib/format";
import { setLanguage } from "../src/lib/i18n.svelte";
import { TunnelWatch } from "../src/lib/tunnel.svelte";
import { BASE, built, json, openSettings, settle, type Request, type Route } from "./settings-support";

/** The Tunnel's answers as the Server gives them (`GET /api/v1/admin/tunnel`). */
type Answer = { state: string; error?: string | null; retry_at?: number | null; cloudflare_access?: boolean };
const answer = (a: Answer) => ({ error: null, retry_at: null, cloudflare_access: false, ...a });

function world(tunnel: { current: Answer | number }, publicUrl: string | null): Route {
  return (r: Request) => {
    if (r.path === "api/v1/admin/tunnel") {
      return typeof tunnel.current === "number" ? { status: tunnel.current } : json(answer(tunnel.current));
    }
    if (r.path === "api/v1/admin/settings/public-url") return json({ public_url: publicUrl, locked: false, warning: null });
    if (r.path === "api/v1/users") return json([{ name: "root", is_admin: true, disabled: false, managed: {} }]);
    if (r.path === "api/v1/admin/databases") return json([]);
    if (r.path === "api/v1/admin/exclude") return json({ patterns: [], managed_by: null });
    if (r.path === "api/v1/databases") return json([]);
    return undefined;
  };
}

async function open(current: Answer | number, publicUrl: string | null = "https://files.example.com") {
  const state = { current };
  const route = world(state, publicUrl);
  const watch = new TunnelWatch(
    (async (url: string, init?: RequestInit) => {
      const path = url.slice(BASE.length);
      const a = await route({ url, path, method: init?.method ?? "GET", headers: {}, body: undefined });
      return new Response(a?.body === undefined ? null : JSON.stringify(a.body), { status: a?.status ?? 404 });
    }) as unknown as typeof fetch,
    BASE,
  );
  await watch.refresh();
  const opened = await openSettings({ admin: true, category: "Server", route, tunnel: watch });
  const part = () => screen.getByRole("region", { name: "Tunnel" });
  return { ...opened, watch, state, part };
}

describe.skipIf(!built)("the Tunnel part of Settings, Server", () => {
  it("says how to turn the Tunnel on, and where the docs are, when it is off", async () => {
    const { part } = await open({ state: "off" });
    const text = part().textContent!;
    expect(text).toContain("The Tunnel is off");
    expect(text).toContain("LOCATE64_TUNNEL_TOKEN");
    expect(text).toContain("Reach it from outside with a Cloudflare Tunnel");
    expect(text).toContain("the deployment guide (docs/deployment.md)");
  });

  it.each([
    [{ state: "waiting_for_admin_password" }, "Waiting for the Admin password"],
    [{ state: "connecting" }, "Connecting to Cloudflare"],
    [{ state: "connected" }, "Connected"],
  ])("shows %j in plain words", async (a, words) => {
    const { part } = await open(a);
    expect(part().textContent).toContain(words);
    expect(part().textContent).not.toContain("The Tunnel is off");
  });

  it("shows a failure with its error and the time of the next try", async () => {
    const retry = Date.UTC(2026, 11, 15, 12, 30, 5) / 1000;
    const { part } = await open({ state: "failed", error: "cloudflared not found", retry_at: retry });
    expect(part().textContent).toContain("Not connected: cloudflared not found");
    expect(part().textContent).toContain(formatTime("en", retry));
  });

  it("says when Cloudflare Access is on", async () => {
    const { part } = await open({ state: "connected", cloudflare_access: true });
    expect(part().textContent).toContain("Cloudflare Access is on");
  });

  it("speaks German", async () => {
    setLanguage("de");
    const { part } = await open({ state: "connecting" });
    expect(part().textContent).toContain("Verbindung zu Cloudflare");
  });

  it("speaks German when it is off, and points to the docs", async () => {
    setLanguage("de");
    const { part } = await open({ state: "off" });
    expect(part().textContent).toContain("Der Tunnel ist aus");
    expect(part().textContent).toContain("docs/deployment.md");
  });

  it("warns when the Tunnel is on and there is no Public URL, and only then", async () => {
    const on = await open({ state: "connected" }, null);
    await waitFor(() => expect(on.part().textContent).toContain("No Public URL is set"));
  });

  it("does not warn with a Public URL, or with the Tunnel off", async () => {
    const withUrl = await open({ state: "connected" }, "https://files.example.com");
    await settle();
    expect(withUrl.part().textContent).not.toContain("No Public URL");
  });

  it("does not warn with the Tunnel off", async () => {
    const off = await open({ state: "off" }, null);
    await settle();
    expect(off.part().textContent).not.toContain("No Public URL");
  });

  it("follows the Server's changes without a reload", async () => {
    const { part, state, watch } = await open({ state: "connecting" });
    expect(part().textContent).toContain("Connecting to Cloudflare");
    state.current = { state: "connected" };
    await watch.onServerEvent("config_changed", { part: "tunnel" });
    await settle();
    expect(part().textContent).toContain("Connected");
    expect(part().textContent).not.toContain("Connecting");
  });

  it("ignores other events", async () => {
    const { part, state, watch } = await open({ state: "connecting" });
    state.current = { state: "connected" };
    await watch.onServerEvent("config_changed", { part: "users" });
    await watch.onServerEvent("index_updated", { database: "main" });
    await settle();
    expect(part().textContent).toContain("Connecting to Cloudflare");
  });

  it("says so when the state cannot be read", async () => {
    const { part } = await open(500);
    expect(part().textContent).toContain("could not be read");
  });

  it("keeps what it knew when a later read fails", async () => {
    const { part, state, watch } = await open({ state: "connected" });
    state.current = 500;
    await watch.refresh();
    await settle();
    expect(part().textContent).toContain("Connected");
  });

  it("has nothing in it that focus could change: no field, button or link", async () => {
    const { part } = await open({ state: "off" });
    expect(within(part()).queryAllByRole("button")).toHaveLength(0);
    expect(within(part()).queryAllByRole("link")).toHaveLength(0);
    expect(within(part()).queryAllByRole("textbox")).toHaveLength(0);
  });
});
