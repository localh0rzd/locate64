// Browser smoke test of "Search locally" through the search window's own UI
// (search-window/20): signs in, turns the toggle on for a Database, confirms the
// Export size, waits for the sync, searches (the Hits must come from the Local
// search, not from the Server), reloads (the toggle comes back with its age),
// and turns it off (OPFS is emptied). Started by
// crates/locate64-server/tests/web_preview.rs; by hand:
//
//   node web/tests/browser/local-toggle.mjs '<json>'
//
// <json>: { base, user, password, database, query, expect: [name, ...] }
// Exit codes: 0 passed, 1 failed, 77 no Chrome found (LOCATE64_CHROME names one).
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { findChrome, launch } from "./cdp.mjs";

if (typeof WebSocket === "undefined") {
  console.error("local-toggle: needs Node 22 or newer (a global WebSocket)");
  process.exit(77);
}
setTimeout(() => {
  console.error("local-toggle: timed out");
  process.exit(1);
}, 150_000).unref();

const config = JSON.parse(process.argv[2]);
const chrome = findChrome();
if (!chrome) {
  console.error("local-toggle: no Chrome/Chromium found (set LOCATE64_CHROME)");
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
  console.error(`local-toggle: ${e.message}`);
  process.exit(1);
}
const failures = [];
const report = (name, ok, detail = "") => {
  console.log(`${ok ? "ok  " : "FAIL"} ${name}${detail ? `: ${detail}` : ""}`);
  if (!ok) failures.push(name);
};
const q = (s) => JSON.stringify(s);

const SEARCH = `input[aria-label="Search files…"]`;
const files = `(async () => { const out = [];
  const walk = async (dir, prefix) => { for await (const [name, h] of dir.entries()) {
    if (h.kind === "directory") await walk(h, prefix + name + "/"); else out.push(prefix + name); } };
  await walk(await navigator.storage.getDirectory(), ""); return out.filter((f) => !f.startsWith(".probe")); })()`;
const toggle = `[...document.querySelectorAll('.sidebar input[type=checkbox]')].find((b) => /locally/i.test(b.getAttribute('aria-label') || ''))`;
const dialogButton = (label) => `[...document.querySelectorAll('[role=alertdialog] button')].find((b) => b.textContent.trim() === ${q(label)})`;
// POST api/v1/search requests the page itself made: a Local search makes none
const serverSearches = `performance.getEntriesByType('resource').filter((e) => e.name.includes('api/v1/search')).length`;
const hitNames = `[...document.querySelectorAll('[role=option] .name')].map((n) => n.textContent.trim()).sort()`;

async function signIn(page) {
  await page.goto(config.base);
  await page.waitFor("the sign-in form", `!!document.querySelector('input[name=username]') || !!document.querySelector('${SEARCH}')`);
  if (await page.eval(`!!document.querySelector('input[name=username]')`)) {
    await page.eval(`document.querySelector('input[name=username]').focus()`);
    await page.type(config.user);
    await page.eval(`document.querySelector('input[name=password]').focus()`);
    await page.type(config.password);
    await page.press("Enter", "Enter", 13, "\r");
  }
  await page.waitFor("the search window", `!!document.querySelector('${SEARCH}')`);
}

async function searchFor(page, text) {
  await page.eval(`(() => { const i = document.querySelector('${SEARCH}'); i.focus(); i.select(); })()`);
  await page.type(text);
}

try {
  const page = await browser.newPage();
  await page.init();
  await signIn(page);

  await page.waitFor("the Search locally toggle", `!!(${toggle})`);
  report("the Database row offers Search locally, off", (await page.eval(`(${toggle}).checked`)) === false);

  // on: the confirmation shows the Export size, and nothing is synced before it
  await page.eval(`(${toggle}).click()`);
  await page.waitFor("the confirmation with its size", `!!(${dialogButton("Sync")}) && !(${dialogButton("Sync")}).disabled`);
  const asked = await page.eval(`document.querySelector('[role=alertdialog]').textContent`);
  report("the confirmation names the download size", /about \d[\d.,]* (B|KiB|MiB)/.test(asked), asked);
  report("nothing is stored before the confirmation", (await page.eval(files)).length === 0);
  await page.eval(`(${dialogButton("Sync")}).click()`);

  // sync: the row says when it was synced and the Chunks are in OPFS
  await page.waitFor("the row's age", `!!document.querySelector('.sidebar .last-synced') && !document.querySelector('.sidebar progress')`, 60_000);
  const stored = await page.eval(files);
  report("the sync stored the Chunks in OPFS", stored.length >= 2, stored.length + " files");
  const kept = () => page.eval(`Object.keys(localStorage).filter((k) => k.startsWith('locate64:search-locally:')).map((k) => localStorage.getItem(k)).join()`);
  report("the toggle is kept for the next visit", (await kept()).includes(config.database), await kept());

  // Hits come from the Local search: no search request reaches the Server
  const before = await page.eval(serverSearches);
  await searchFor(page, config.query);
  await page.waitFor("the Hits", `${hitNames}.length > 0`);
  const hits = await page.eval(hitNames);
  report("the Hits are the fixture names", JSON.stringify(hits) === JSON.stringify([...config.expect].sort()), JSON.stringify(hits));
  report("a Local search sends no search request to the Server", (await page.eval(serverSearches)) === before, `${before} -> ${await page.eval(serverSearches)}`);

  // reload: the toggle is on again, with its age, without a sync
  await page.goto(config.base);
  await page.waitFor("the search window", `!!document.querySelector('${SEARCH}')`);
  await page.waitFor("the restored toggle with its age", `!!(${toggle}) && (${toggle}).checked && !!document.querySelector('.sidebar .last-synced')`);
  const age = await page.eval(`document.querySelector('.sidebar .last-synced').textContent`);
  report("a reload restores the toggle with its age", /synced/.test(age), age);
  report("a reload shows no confirmation", (await page.eval(`!document.querySelector('[role=alertdialog]')`)) === true);
  const restoredBefore = await page.eval(serverSearches);
  await searchFor(page, config.query);
  await page.waitFor("the Hits after the reload", `${hitNames}.length > 0`);
  report("the restored index answers Queries locally", JSON.stringify(await page.eval(hitNames)) === JSON.stringify([...config.expect].sort()) && (await page.eval(serverSearches)) === restoredBefore);

  // Settings lists the same Databases from the same model: the toggle is on there, with the sizes and the browser's quota
  const settingsToggle = `document.querySelector('#search-locally input[data-locally]')`;
  await page.eval(`(() => { history.pushState({}, '', new URL('settings', document.baseURI)); dispatchEvent(new PopStateEvent('popstate')); })()`);
  await page.waitFor("the Settings section", `!!(${settingsToggle})`);
  report("Settings shows the toggle on, as the sidebar did", (await page.eval(`(${settingsToggle}).checked`)) === true);
  await page.waitFor("the storage estimate", `!!document.querySelector('#search-locally .storage-estimate')`);
  const estimate = await page.eval(`document.querySelector('#search-locally .storage-estimate').textContent`);
  report("Settings shows the browser's usage and quota", /stores .* of the .* it allows/.test(estimate), estimate);
  await page.waitFor("the Export size and stored bytes", `/Export size: \\d/.test(document.querySelector('#search-locally .locally-list').textContent) && /Stored here: [1-9]/.test(document.querySelector('#search-locally .locally-list').textContent)`);
  report("Settings shows the Export size and the bytes stored", true, await page.eval(`document.querySelector('#search-locally .locally-list').textContent`));

  // off from Settings: OPFS is emptied and the toggle is forgotten, and the search window agrees when the user returns
  await page.eval(`(${settingsToggle}).click()`);
  await page.waitFor("OPFS emptied", `${files}.then((f) => f.length === 0)`, 30_000);
  report("turning it off empties OPFS", (await page.eval(files)).length === 0);
  report("turning it off forgets the toggle", !(await kept()).includes(config.database), await kept());
  await page.eval(`history.back()`);
  await page.waitFor("the search window again", `!!(${toggle})`);
  report("the toggle is off in the row", (await page.eval(`(${toggle}).checked`)) === false);
  await searchFor(page, config.query);
  await page.waitFor("the Server's Hits", `${hitNames}.length > 0`);
  report("the Server answers again", (await page.eval(serverSearches)) > restoredBefore);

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
