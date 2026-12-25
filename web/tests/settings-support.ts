import { cleanup, render } from "@testing-library/svelte";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { tick } from "svelte";
import { afterEach, vi } from "vitest";
import Settings from "../src/components/Settings.svelte";
import { AdminResponses } from "../src/lib/admin-responses";
import { SERVER_API } from "../src/lib/server-api";
import type { TransformPresetChoice } from "../src/lib/types";
import { setLanguage } from "../src/lib/i18n.svelte";
import type { TunnelWatch } from "../src/lib/tunnel.svelte";
import { buildSettingsPlatform } from "../src/lib/platform";
import { SettingsHost } from "../src/lib/settings-host";
import { LocalState } from "../src/lib/storage";
import type { SettingsCategory, SettingsModel, SettingsViewState } from "../src/lib/types";

// These tests run the real settings model: they need `npm run wasm` (scripts/build-wasm.sh).
export const wasmFile = join(process.cwd(), "src/lib/wasm/locate64_wasm_bg.wasm");
export const built = existsSync(wasmFile);

export const BASE = "https://h.example/locate64/";
export const SERVER = "https://h.example/locate64";

export interface Request {
  url: string;
  /** The path below the base (`api/v1/users`), with the query. */
  path: string;
  method: string;
  headers: Record<string, string>;
  body: any;
}

/** What the fake Server answers: a status and a JSON body (or `undefined` for none). */
export type Answer = { status?: number; body?: unknown } | undefined;
export type Route = (request: Request) => Answer | Promise<Answer>;

export const json = (body: unknown, status = 200) => ({ status, body });

const stops: (() => void)[] = [];

/** The page's stylesheet in the document: jsdom has no layout but it does cascade (`position`, `height`). */
export function useAppCss() {
  const style = document.createElement("style");
  style.textContent = readFileSync(join(process.cwd(), "src/app.css"), "utf8");
  document.head.appendChild(style);
  stops.push(() => style.remove());
}
export function stopAll() {
  for (const stop of stops.splice(0)) stop();
}

afterEach(async () => {
  stopAll();
  await tick();
  cleanup();
  await tick();
  setLanguage("en");
  vi.useRealTimers();
});

export interface OpenOptions {
  admin: boolean;
  /** Who looks at the page: a signed-in User (the default) or the Guest. */
  viewer?: "user" | "guest";
  /** Answers the Server's API; a request nobody answers gets 404. */
  route?: Route;
  /** The category to open on (the model's own `SettingsOpened`); the first one by default. */
  category?: SettingsCategory;
  /** What the Admin's Tunnel part shows (the app's own `TunnelWatch`). */
  tunnel?: TunnelWatch;
  /** Timers for the progress polling; the default is the browser's. */
  timers?: { setTimeout: (fn: () => void, ms: number) => unknown; clearTimeout: (h: unknown) => void };
}

/** Opens the Settings dialog over the real model, with a fake fetch; returns what it asked of the Server. */
export async function openSettings(options: OpenOptions) {
  const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
  wasm.initSync({ module: readFileSync(wasmFile) });
  const model: SettingsModel = new wasm.SettingsWindowModel(
    JSON.stringify(buildSettingsPlatform({ navigator: { language: "en-US" }, server: SERVER, admin: options.admin, viewer: options.viewer })),
  );
  const requests: Request[] = [];
  const map = new Map<string, string>();
  const storage = {
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => void map.set(k, v),
    removeItem: (k: string) => void map.delete(k),
  };
  const notices: string[] = [];
  const responses = new AdminResponses();
  const signedOut = vi.fn();
  const signIn = vi.fn();
  const back = vi.fn();
  let alive = true;
  let rerender: ((props: any) => Promise<void>) | undefined;
  const fakeFetch = (async (url: string, init?: RequestInit) => {
    const request: Request = {
      url,
      path: url.slice(BASE.length),
      method: init?.method ?? "GET",
      headers: (init?.headers ?? {}) as Record<string, string>,
      body: init?.body === undefined ? undefined : JSON.parse(init.body as string),
    };
    requests.push(request);
    const answer = (await options.route?.(request)) ?? { status: 404 };
    return new Response(answer.body === undefined ? null : JSON.stringify(answer.body), { status: answer.status ?? 200 });
  }) as unknown as typeof fetch;
  const host: SettingsHost = new SettingsHost(model, {
    fetch: fakeFetch,
    base: BASE,
    state: new LocalState(storage, "/locate64/"),
    onView: (v: SettingsViewState) => queueMicrotask(() => alive && void rerender?.({ view: v })),
    onNotice: (m) => void notices.push(m.id),
    onLanguage: setLanguage,
    onSignedOut: signedOut,
    onSignIn: signIn,
    onClose: () => back(),
    guest: options.viewer === "guest",
    responses,
    ...(options.timers ?? {}),
  });
  host.start();
  if (options.category) host.send({ SettingsOpened: { category: options.category } });
  const transformPresets: TransformPresetChoice[] = JSON.parse(wasm.transformPresets());
  // what App gives the parts of the page that read the Server themselves
  const context = new Map([[SERVER_API, { fetch: fakeFetch, base: BASE, onSignedOut: signedOut }]]);
  const result = render(Settings, { props: { view: host.view(), marks: host.marks, server: SERVER, send: (e: any) => host.send(e), responses, transformPresets, tunnel: options.tunnel }, context });
  rerender = result.rerender as any;
  stops.push(() => {
    alive = false;
    host.close();
  });
  await settle();
  return { host, requests, notices, signedOut, signIn, back };
}

/** Lets the pending answers and re-renders happen. */
export async function settle() {
  for (let i = 0; i < 5; i++) {
    await new Promise((r) => setTimeout(r, 0));
    await tick();
  }
}
