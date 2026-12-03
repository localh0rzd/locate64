// Benchmark (not a test): assembles and loads a Synced index from an in-memory Chunk store in a Web
// Worker of a real headless Chrome/Chromium, and records its peak memory (export-sync/11). The
// browser counterpart of `examples/sync_bench.rs`.
//
//   sh scripts/build-wasm.sh        # the wasm build the app uses (web/src/lib/wasm)
//   LOCATE64_BENCH_ENTRIES=10000000 LOCATE64_BENCH_PACK=/tmp/x/ten-million.pack \
//       cargo bench -p locate64-core --bench export_sync
//   node web/tests/browser/sync-bench.mjs /tmp/x/ten-million.pack
//
// It serves the wasm build and the pack (the Chunk list and its Chunks, see
// crates/locate64-core/benches/synthetic/mod.rs) from a throwaway local HTTP server, fetches the
// pack in the Worker, keeps the Chunks in a JS `Map` (the in-memory Chunk store; its values are
// views into the one fetched buffer) and drives the sync engine (`SyncEngine.begin`,
// `finish`), which assembles through the same code as the Worker. Prints: the wasm linear
// memory (peak: it never shrinks), and the high-water mark of the renderer process' resident set
// (`VmHWM` in /proc, so Linux only) next to the browser process'.
// Exit codes: 0 done, 1 failed, 77 no Chrome found (LOCATE64_CHROME names one).
import { createServer } from "node:http";
import { createReadStream, mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { findChrome, launch } from "./cdp.mjs";

const pack = process.argv[2];
if (!pack) {
  console.error("usage: sync-bench.mjs <pack file>");
  process.exit(1);
}
const wasmDir = resolve(dirname(fileURLToPath(import.meta.url)), "../../src/lib/wasm");
const chrome = findChrome();
if (!chrome) {
  console.error("sync-bench: no Chrome/Chromium found (set LOCATE64_CHROME)");
  process.exit(77);
}
const limitSeconds = Number(process.env.LOCATE64_BENCH_TIMEOUT ?? 600);
setTimeout(() => {
  console.error("sync-bench: timed out");
  process.exit(1);
}, limitSeconds * 1000).unref();

const workerSource = `
import init, { SyncEngine } from "/wasm/locate64_wasm.js";
const mib = (n) => +(n / 1048576).toFixed(0);
self.onmessage = async () => {
  try {
    const wasm = await init();
    const started = performance.now();
    const buf = await (await fetch("/pack")).arrayBuffer();
    const view = new DataView(buf);
    const jsonLen = view.getUint32(0, true);
    const listJson = new TextDecoder().decode(new Uint8Array(buf, 4, jsonLen));
    let at = 4 + jsonLen;
    const count = view.getUint32(at, true);
    at += 4;
    const chunks = new Map();
    for (let i = 0; i < count; i++) {
      let hex = "";
      for (let j = 0; j < 32; j++) hex += view.getUint8(at + j).toString(16).padStart(2, "0");
      const len = view.getUint32(at + 32, true);
      chunks.set(hex, new Uint8Array(buf, at + 36, len));
      at += 36 + len;
    }
    const backend = {
      has: (h) => chunks.has(h),
      get: (h) => chunks.get(h),
      put: (h, b) => void chunks.set(h, b.slice()),
      remove: (h) => void chunks.delete(h),
      list: () => JSON.stringify([...chunks.keys()]),
      listIdle: () => JSON.stringify([...chunks.keys()]),
    };
    const loaded = performance.now();
    const memoryBefore = wasm.memory.buffer.byteLength;
    const engine = new SyncEngine();
    const session = engine.begin("bench", "https://bench.invalid", "bench", listJson, null, true, backend);
    const missing = session.missing().length;
    const assembling = performance.now();
    const answer = JSON.parse(session.finish(Math.floor(Date.now() / 1000)));
    const done = performance.now();
    postMessage({
      ok: answer.result === "swapped",
      result: answer.result,
      missing,
      chunks: count,
      packMiB: mib(buf.byteLength),
      readMs: Math.round(loaded - started),
      assembleMs: Math.round(done - assembling),
      wasmMiBBefore: mib(memoryBefore),
      wasmMiB: mib(wasm.memory.buffer.byteLength),
      jsHeapMiB: performance.memory ? mib(performance.memory.usedJSHeapSize) : null,
    });
  } catch (e) {
    postMessage({ ok: false, error: String(e && e.stack || e) });
  }
};
`;

const files = new Map([
  ["/", ["text/html", Buffer.from("<!doctype html><title>sync-bench</title>")]],
  ["/worker.js", ["text/javascript", Buffer.from(workerSource)]],
]);
const server = createServer((req, res) => {
  const path = new URL(req.url, "http://x").pathname;
  if (path === "/pack") {
    res.writeHead(200, { "content-type": "application/octet-stream", "content-length": statSync(pack).size });
    createReadStream(pack).pipe(res);
    return;
  }
  if (path.startsWith("/wasm/") && !path.includes("..")) {
    const file = join(wasmDir, path.slice(6));
    try {
      const type = file.endsWith(".wasm") ? "application/wasm" : "text/javascript";
      res.writeHead(200, { "content-type": type });
      res.end(readFileSync(file));
    } catch {
      res.writeHead(404).end();
    }
    return;
  }
  const hit = files.get(path);
  if (!hit) return res.writeHead(404).end();
  res.writeHead(200, { "content-type": hit[0] }).end(hit[1]);
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const base = `http://127.0.0.1:${server.address().port}`;

const profile = mkdtempSync(join(tmpdir(), "locate64-chrome-"));
let browser = null;
const cleanup = () => {
  try {
    browser?.child.kill("SIGKILL");
  } catch {}
  rmSync(profile, { recursive: true, force: true });
};
process.on("exit", cleanup);

const peakRss = (pid) => {
  try {
    const status = readFileSync(`/proc/${pid}/status`, "utf8");
    return Number(/VmHWM:\s+(\d+)/.exec(status)[1]) / 1024;
  } catch {
    return null;
  }
};

try {
  browser = await launch(chrome, profile);
  const version = await browser.send("Browser.getVersion");
  const page = await browser.newPage();
  await page.init();
  await page.goto(`${base}/`);
  await page.waitFor("the page", `document.readyState === "complete" && location.href.startsWith(${JSON.stringify(base)})`);
  await page.eval(`(() => {
    window.__result = null;
    const w = new Worker("/worker.js", { type: "module" });
    w.onmessage = (e) => { window.__result = e.data; };
    w.onerror = (e) => { window.__result = { ok: false, error: "worker error " + e.message }; };
    w.postMessage("go");
  })()`);
  const result = await page.waitFor("the Worker", "window.__result", limitSeconds * 1000);
  const info = await browser.send("SystemInfo.getProcessInfo");
  const processes = info.processInfo.map((p) => ({ type: p.type, peakRssMiB: peakRss(p.id) }));
  console.log(`browser: ${version.product}`);
  console.log(JSON.stringify(result));
  console.log(`process high-water resident sets (MiB, from /proc): ${JSON.stringify(processes)}`);
  if (!result.ok) process.exitCode = 1;
} catch (e) {
  console.error(`sync-bench: ${e.message}`);
  process.exitCode = 1;
} finally {
  server.close();
  cleanup();
}
process.exit(process.exitCode ?? 0);
