// Browser smoke test of the web Worker that syncs a Database into OPFS and
// searches it (export-sync/10). Drives a real headless Chrome against a running
// Server that serves the built web app: signs in through the page, starts the
// built Worker bundle by hand (the search window has no toggle for it yet,
// search-window/20) and speaks its message protocol. Started by
// crates/locate64-server/tests/web_preview.rs; by hand:
//
//   node web/tests/browser/local-sync.mjs '<json>'
//
// <json>: { base, user, password, database, worker, query, expect: [name, ...], other }
//   worker: the path of the Worker bundle below the base (assets/worker-*.js)
// Exit codes: 0 passed, 1 failed, 77 no Chrome found (LOCATE64_CHROME names one).
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { findChrome, launch } from "./cdp.mjs";

if (typeof WebSocket === "undefined") {
  console.error("local-sync: needs Node 22 or newer (a global WebSocket)");
  process.exit(77);
}
setTimeout(() => {
  console.error("local-sync: timed out");
  process.exit(1);
}, 150_000).unref();

const config = JSON.parse(process.argv[2]);
const chrome = findChrome();
if (!chrome) {
  console.error("local-sync: no Chrome/Chromium found (set LOCATE64_CHROME)");
  process.exit(77);
}
const profile = mkdtempSync(join(tmpdir(), "locate64-chrome-"));
let browser = null;
process.on("exit", () => {
  try {
    browser?.child.kill("SIGKILL");
  } catch {}
  rmSync(profile, { recursive: true, force: true });
});
try {
  browser = await launch(chrome, profile);
} catch (e) {
  console.error(`local-sync: ${e.message}`);
  process.exit(1);
}
const failures = [];
const report = (name, ok, detail = "") => {
  console.log(`${ok ? "ok  " : "FAIL"} ${name}${detail ? `: ${detail}` : ""}`);
  if (!ok) failures.push(name);
};
const q = (s) => JSON.stringify(s);
const server = config.base.replace(/\/+$/, "");
const key = { server, user: config.user };

// The page side: a Worker of the built bundle and a `call` that resolves with the
// answer and the progress it saw. `window.__files()` lists OPFS file paths.
const helper = `(() => {
  window.__start = () => new Promise((resolve) => {
    const w = new Worker(${q(config.base + config.worker)}, { type: "module" });
    let next = 1; const pending = new Map();
    const api = { state: "starting", reason: null,
      call(msg) { const id = next++; return new Promise((res) => { pending.set(id, { res, progress: [] }); w.postMessage({ id, ...msg }); }); } };
    w.onmessage = (e) => { const m = e.data;
      if (m.type === "ready") { api.state = "ready"; resolve(api); }
      else if (m.type === "unavailable") { api.state = "unavailable"; api.reason = m.reason; resolve(api); }
      else { const p = pending.get(m.id); if (!p) return;
        if (m.type === "progress") p.progress.push(m.percent);
        else { pending.delete(m.id); p.res({ ...m, progress: p.progress }); } } };
    w.onerror = (e) => { api.state = "unavailable"; api.reason = "worker error " + e.message; resolve(api); };
    window.__worker = w;
  });
  window.__files = async () => { const out = [];
    const walk = async (dir, prefix) => { for await (const [name, h] of dir.entries()) {
      if (h.kind === "directory") await walk(h, prefix + name + "/"); else out.push(prefix + name); } };
    await walk(await navigator.storage.getDirectory(), ""); return out; };
})()`;

async function signIn(page) {
  await page.goto(config.base);
  await page.waitFor("the sign-in form", `!!document.querySelector('input[name=username]') || !!document.querySelector('input[aria-label="Search files…"]')`);
  if (await page.eval(`!!document.querySelector('input[name=username]')`)) {
    await page.eval(`document.querySelector('input[name=username]').focus()`);
    await page.type(config.user);
    await page.eval(`document.querySelector('input[name=password]').focus()`);
    await page.type(config.password);
    await page.press("Enter", "Enter", 13, "\r");
  }
  await page.waitFor("the search window", `!!document.querySelector('input[aria-label="Search files…"]')`);
}

const startWorker = async (page) => {
  await page.eval(helper);
  return page.eval(`window.__start().then((a) => { window.__api = a; return { state: a.state, reason: a.reason }; })`);
};
const call = (page, msg) => page.eval(`window.__api.call(${JSON.stringify(msg)})`);
const names = (hits) => hits.map((h) => String(h.path ?? h.name ?? JSON.stringify(h)).split("/").pop());
const search = (page, k, database, query) =>
  call(page, { op: "search", request: { key: k, database, query, order: "ranked", now: Math.floor(Date.now() / 1000), zone: null } });
const sync = (page, k = key) => call(page, { op: "sync", request: { key: k, base: config.base, database: config.database, foldedNames: true } });

try {
  const page = await browser.newPage();
  await page.init();
  await signIn(page);

  const started = await startWorker(page);
  report("the Worker starts under the CSP", started.state === "ready", JSON.stringify(started));

  const first = await sync(page);
  const outcome = first.value ?? {};
  report("sync of the fixture Database ends synced", first.type === "result" && outcome.status === "synced" && outcome.storedBytes > 0, JSON.stringify(first.value ?? first));
  report("sync reports progress up to 100", first.progress.length > 0 && first.progress.at(-1) === 100, JSON.stringify(first.progress));
  const files = await page.eval(`window.__files()`);
  report("the Chunks are in OPFS", files.length >= 2, files.length + " files");

  const hit = await search(page, key, config.database, config.query);
  const found = names(hit.value?.hits ?? []).sort();
  report("a Query in the Worker finds the fixture names", JSON.stringify(found) === JSON.stringify([...config.expect].sort()), JSON.stringify(hit.value ?? hit));

  // a new page load and Worker: the stored index comes back without any Chunk download
  await page.goto(config.base);
  await page.waitFor("the search window", `!!document.querySelector('input[aria-label="Search files…"]')`);
  await startWorker(page);
  const restored = await call(page, { op: "restore", request: { key, base: config.base, database: config.database } });
  report("a new Worker restores the stored index", restored.value?.status === "restored", JSON.stringify(restored.value ?? restored));
  const again = await search(page, key, config.database, config.query);
  report("the restored index answers Queries", names(again.value?.hits ?? []).length === config.expect.length);
  const second = await sync(page);
  report("a second sync is up to date (the Worker's own requests are not visible to the page, so this is the evidence of the conditional request)", second.value?.status === "up-to-date", JSON.stringify(second.value ?? second));

  // another User of the same Server sees nothing of this one
  const stranger = { server, user: config.other };
  const none = await search(page, stranger, config.database, config.query);
  report("another User's key finds no index", none.type === "error" && none.kind === "no-index", JSON.stringify(none));
  const strangerRestore = await call(page, { op: "restore", request: { key: stranger, base: config.base, database: config.database } });
  report("another User's key restores nothing", strangerRestore.value?.status === "none", JSON.stringify(strangerRestore.value ?? strangerRestore));

  // turning "search locally" off
  await call(page, { op: "discard", request: { key, database: config.database } });
  const stored = await call(page, { op: "stored", request: { key, database: config.database } });
  report("discarding leaves no stored bytes", stored.value === 0, JSON.stringify(stored.value));
  const gone = await search(page, key, config.database, config.query);
  report("a discarded index answers index-removed", gone.type === "error" && gone.kind === "index-removed", JSON.stringify(gone));
  const leftover = (await page.eval(`window.__files()`)).filter((f) => !f.startsWith(".probe"));
  report("discarding deletes the Chunk files", leftover.length === 0, JSON.stringify(leftover));

  // sign-out through the real page deletes all of this User's data
  const resynced = await sync(page);
  report("sync again after discard", resynced.value?.status === "synced", JSON.stringify(resynced.value ?? resynced));
  // this Worker holds the index while the page signs out: it has to hear of the wipe (through the channel) and drop it
  await page.eval(`window.__holder = window.__api`);
  const held = await search(page, key, config.database, config.query);
  report("the Worker holds the index before sign-out", held.type === "result" && (held.value?.hits ?? []).length > 0, JSON.stringify(held.value ?? held));
  await page.eval(`document.querySelector('.user-menu button').click()`);
  await page.waitFor("the user menu", `!![...document.querySelectorAll('[role=menuitem]')].find((b) => b.textContent === 'Sign out')`);
  await page.eval(`[...document.querySelectorAll('[role=menuitem]')].find((b) => b.textContent === 'Sign out').click()`);
  await page.waitFor("the sign-in page", `!!document.querySelector('input[name=username]')`);
  await page.eval(helper);
  const after = (await page.eval(`window.__files()`)).filter((f) => !f.startsWith(".probe"));
  report("sign-out deletes the User's data in OPFS", after.length === 0, JSON.stringify(after));
  // the Worker that held the index (not a fresh one, which could never have had it) now has none
  const signedOut = await page.eval(
    `window.__holder.call(${JSON.stringify({ op: "search", request: { key, database: config.database, query: config.query, order: "ranked", now: Math.floor(Date.now() / 1000), zone: null } })})`,
  );
  report("the Worker that held the index finds none after sign-out", signedOut.type === "error" && signedOut.kind === "index-removed", JSON.stringify(signedOut));
  await startWorker(page);
  const restoredAfter = await call(page, { op: "restore", request: { key, base: config.base, database: config.database } });
  report("a new Worker restores nothing after sign-out", restoredAfter.value?.status === "none", JSON.stringify(restoredAfter.value ?? restoredAfter));

  const persisted = await page.eval(`navigator.storage.persisted().then((p) => String(p))`);
  console.log(`info persisted: ${persisted}`);

  await page.drainViolations();
  const csp = page.problems.filter((p) => /Content Security Policy/i.test(p));
  report("no CSP violations", page.violations.length === 0 && csp.length === 0, JSON.stringify([...page.violations, ...csp]));
  const other = page.problems.filter((p) => !/Content Security Policy/i.test(p) && !/willReadFrequently/.test(p) && !/401.*\/api\/v1\/(user|databases)/.test(p) && !/Failed to load resource.*(401|404)/.test(p));
  report("no console errors or exceptions", other.length === 0, JSON.stringify(other));
} catch (e) {
  report("the script ran to the end", false, String(e.stack ?? e).split("\n").slice(0, 3).join(" | "));
} finally {
  await browser.close();
}
process.exit(failures.length === 0 ? 0 : 1);
