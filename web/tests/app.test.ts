import { cleanup, render, waitFor } from "@testing-library/svelte";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { existsSync } from "node:fs";

const wasmFile = join(process.cwd(), "src/lib/wasm/locate64_wasm_bg.wasm");

vi.mock("../src/lib/wasm", async () => {
  const wasm: any = await import("../src/lib/wasm/locate64_wasm.js");
  wasm.initSync({ module: readFileSync(wasmFile) });
  return {
    createModel: async (sources: unknown, platform: unknown) =>
      new wasm.SearchWindowModel(JSON.stringify(sources), JSON.stringify(platform)),
  };
});

class FakeEventSource {
  static all: FakeEventSource[] = [];
  closed = false;
  readyState = 1;
  listeners = new Map<string, (e: { data: string }) => void>();
  constructor(public url: string) {
    FakeEventSource.all.push(this);
  }
  addEventListener(name: string, l: (e: { data: string }) => void) {
    this.listeners.set(name, l);
  }
  close() {
    this.closed = true;
  }
}

afterEach(() => {
  cleanup();
  FakeEventSource.all = [];
  vi.unstubAllGlobals();
});

describe.skipIf(!existsSync(wasmFile))("App boot", () => {
  it("keeps one window when boots overlap: a stale boot is dropped and the old host is closed", async () => {
    vi.stubGlobal("EventSource", FakeEventSource);
    let userCalls = 0;
    const gates: (() => void)[] = [];
    vi.stubGlobal("fetch", async (url: string) => {
      if (url.endsWith("api/v1/user")) {
        userCalls++;
        // the later boots wait, so that they overlap
        if (userCalls > 1) await new Promise<void>((r) => gates.push(r));
        return new Response(JSON.stringify({ username: "u", is_admin: false }), { status: 200 });
      }
      if (url.endsWith("api/v1/databases")) return new Response(JSON.stringify([{ name: "media" }]), { status: 200 });
      return new Response("[]", { status: 200 });
    });
    const { default: App } = await import("../src/App.svelte");
    render(App);
    await waitFor(() => expect(FakeEventSource.all).toHaveLength(1));
    const resync = () => FakeEventSource.all.find((s) => !s.closed)!.listeners.get("resync")!({ data: "{}" });
    resync(); // boot 2 starts and waits
    await waitFor(() => expect(userCalls).toBe(2));
    resync(); // the first window is still up: a third boot overlaps the second
    await waitFor(() => expect(userCalls).toBe(3));
    gates.forEach((release) => release());
    await waitFor(() => expect(FakeEventSource.all.filter((s) => !s.closed)).toHaveLength(1));
    await new Promise((r) => setTimeout(r, 50));
    // exactly one stream is open, and every other host was closed
    expect(FakeEventSource.all.filter((s) => !s.closed)).toHaveLength(1);
  });
});
