// Browser smoke test of the Preview pane (content-access/07): drives a real
// headless Chrome against a running Server that serves the built web app
// (`web/dist`) with fixture files, signs in through the page, previews each
// fixture kind and checks what the pane shows, that nothing violates the CSP,
// that pdf.js renders, that text stays text and that seeking sends range
// requests. Started by crates/locate64-server/tests/web_preview.rs; can be run
// by hand against any Server:
//
//   node web/tests/browser/smoke.mjs '<json>'
//
// <json>: { base, sessions: [{ user, password, checks: [{ name, kind, ... }] }] }
// Exit codes: 0 passed, 1 failed, 77 no Chrome found (LOCATE64_CHROME names one).
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DESKTOP, findChrome, launch } from "./cdp.mjs";

if (typeof WebSocket === "undefined") {
  console.error("smoke: needs Node 22 or newer (a global WebSocket)");
  process.exit(77);
}

// a stuck page must not hang the test that runs this
setTimeout(() => {
  console.error("smoke: timed out");
  process.exit(1);
}, 150_000).unref();

const config = JSON.parse(process.argv[2]);
const chrome = findChrome();
if (!chrome) {
  console.error("smoke: no Chrome/Chromium found (set LOCATE64_CHROME)");
  process.exit(77);
}

const profile = mkdtempSync(join(tmpdir(), "locate64-chrome-"));
let browser = null;
// process.exit skips `finally`: whatever way this ends, Chrome and its profile go
process.on("exit", () => {
  try {
    browser?.child.kill("SIGKILL");
  } catch {}
  rmSync(profile, { recursive: true, force: true });
});
try {
  browser = await launch(chrome, profile);
} catch (e) {
  console.error(`smoke: ${e.message}`);
  process.exit(1);
}
const failures = [];
const report = (name, ok, detail = "") => {
  console.log(`${ok ? "ok  " : "FAIL"} ${name}${detail ? `: ${detail}` : ""}`);
  if (!ok) failures.push(name);
};

const q = (s) => JSON.stringify(s);
const preview = "document.querySelector('aside.preview')";

async function signIn(page, session) {
  await page.goto(config.base);
  await page.waitFor("the sign-in form", `!!document.querySelector('input[name=username]') || !!document.querySelector('input[aria-label="Search files…"]')`);
  if (await page.eval(`!!document.querySelector('input[name=username]')`)) {
    await page.eval(`document.querySelector('input[name=username]').focus()`);
    await page.type(session.user);
    await page.eval(`document.querySelector('input[name=password]').focus()`);
    await page.type(session.password);
    await page.press("Enter", "Enter", 13, "\r");
  }
  await page.waitFor("the search window", `!!document.querySelector('input[aria-label="Search files…"]')`);
}

/** Searches for `name`, focuses the first Hit and makes sure the Preview pane is open on it. */
async function previewOf(page, name) {
  await page.goto(config.base);
  await page.waitFor("the Query field", `!!document.querySelector('input[aria-label="Search files…"]')`);
  await page.eval(`document.querySelector('input[aria-label="Search files…"]').focus()`);
  await page.type(name);
  await page.waitFor(`a Hit for ${name}`, `document.querySelectorAll('[role=option]').length > 0 && document.body.textContent.includes(${q(name)})`);
  await page.press("ArrowDown", "ArrowDown", 40);
  await page.waitFor("focus in the results", `document.activeElement && document.activeElement.classList.contains('scroller')`);
  if (!(await page.eval(`!!${preview}`))) await page.press(" ", "Space", 32, " ");
  await page.waitFor("the Preview pane", `!!${preview}`);
  await page.waitFor(`the Preview of ${name}`, `${preview}.querySelector('.preview-name')?.textContent === ${q(name)}`);
}

const waitContent = (page, what, expr) => page.waitFor(what, `${preview} && (${expr})`);

const checks = {
  async text(page, c) {
    await waitContent(page, "the text", `${preview}.querySelector('pre.preview-text')`);
    const info = await page.eval(`(() => { const pre = ${preview}.querySelector('pre.preview-text');
      return { text: pre.textContent, children: pre.children.length, markup: ${preview}.querySelectorAll('b, img, script, i').length }; })()`);
    report(`${c.name}: markup shows as literal text`, info.text === c.text && info.children === 0 && info.markup === 0, JSON.stringify(info));
  },
  async image(page, c) {
    await waitContent(page, "the image", `${preview}.querySelector('img.preview-image')?.naturalWidth > 0`);
    report(`${c.name}: image loads`, true);
  },
  async pdf(page, c) {
    await waitContent(page, "the PDF page", `${preview}.querySelector('canvas.pdf-canvas')?.width > 0 && ${preview}.querySelector('.pdf-page')?.textContent.includes('1 of 1')`);
    // the fixture draws a black box: the canvas must hold dark pixels once pdf.js has rendered
    await page.waitFor("pdf.js to draw", `(() => { const c = ${preview}.querySelector('canvas.pdf-canvas'); const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
      for (let i = 0; i < d.length; i += 4) if (d[i + 3] > 0 && d[i] < 40 && d[i + 1] < 40 && d[i + 2] < 40) return true; return false; })()`);
    // a real dedicated worker (Chrome lists it without a URL), not pdf.js's main-thread fallback
    const { targetInfos } = await page.browser.send("Target.getTargets");
    const worker = targetInfos.some((t) => t.type === "worker");
    report(`${c.name}: pdf.js renders under the CSP in a worker`, worker, worker ? "" : "no worker target");
  },
  async audio(page, c) {
    await waitContent(page, "audio metadata", `${preview}.querySelector('audio[controls]')?.readyState >= 1`);
    const d = await page.eval(`${preview}.querySelector('audio').duration`);
    report(`${c.name}: audio element has metadata`, d > 0.5 && d < 2, String(d));
  },
  async video(page, c) {
    await waitContent(page, "video metadata", `${preview}.querySelector('video[controls]')?.readyState >= 1`);
    const before = page.requests.length;
    await page.eval(`new Promise((resolve, reject) => { const v = ${preview}.querySelector('video');
      setTimeout(() => reject(new Error('no seeked event')), 10000);
      v.addEventListener('seeked', () => resolve(true), { once: true }); v.currentTime = v.duration * 0.8; })`);
    await page.waitFor("the seek to settle", `${preview}.querySelector('video').readyState >= 2`);
    // the seek is to 80%: a Range request that starts between halfway and 95% into the file (not the index at the tail), answered with 206
    const matching = () =>
      page.requests.slice(before).filter((r) => {
        const start = /^bytes=(\d+)-/.exec(r.headers.Range ?? r.headers.range ?? "")?.[1];
        return r.url.includes("/content?") && start !== undefined && Number(start) >= c.size * 0.5 && Number(start) < c.size * 0.95;
      });
    const deadline = Date.now() + 10_000;
    while ((matching().length === 0 || matching().some((r) => r.status === null)) && Date.now() < deadline) await new Promise((r) => setTimeout(r, 50));
    const ranged = matching();
    report(`${c.name}: seeking sends range requests`, ranged.length > 0 && ranged.every((r) => r.status === 206), JSON.stringify(ranged.length ? ranged.map((r) => [r.headers.Range ?? r.headers.range, r.status]) : { all: page.requests.slice(before).filter((r) => r.url.includes("/content?")).map((r) => [r.headers.Range ?? r.headers.range, r.status]), size: c.size }));
  },
  async archive(page, c) {
    await waitContent(page, "the listing", `${preview}.querySelector('table.preview-archive tbody tr')`);
    const rows = await page.eval(`[...${preview}.querySelectorAll('table.preview-archive tbody tr')].map((r) => r.firstElementChild.textContent)`);
    report(`${c.name}: archive listing`, c.entries.every((e) => rows.includes(e)), JSON.stringify(rows));
  },
  async folder(page, c) {
    await waitContent(page, "the folder line", `${preview}.querySelector('.preview-folder')`);
    const text = await page.eval(`${preview}.querySelector('.preview-folder').textContent`);
    report(`${c.name}: folder summary`, text.startsWith(c.prefix), text);
  },
  async none(page, c) {
    await waitContent(page, "the reason", `${preview}.textContent.includes(${q(c.reason)})`);
    report(`${c.name}: says why there is no preview`, true);
  },
  // A folder's second line on a 375 px wide phone: "path · Folder size · date".
  async phoneRow(page, c) {
    // the Thumbnails check before this one left that view mode saved, and a phone shows no view switcher
    await page.eval(`[...document.querySelectorAll('.segmented button')].find((b) => b.textContent === 'List').click()`);
    await page.send("Emulation.setDeviceMetricsOverride", { width: 375, height: 700, deviceScaleFactor: 1, mobile: true });
    await page.goto(config.base);
    await page.waitFor("the Query field", `!!document.querySelector('input[aria-label="Search files…"]')`);
    await page.eval(`document.querySelector('input[aria-label="Search files…"]').focus()`);
    await page.type(c.name);
    await page.waitFor("the two-line row", `[...document.querySelectorAll('.row.two-line')].some((r) => r.querySelector('.name')?.textContent === ${q(c.name)})`);
    const line = await page.eval(`[...document.querySelectorAll('.row.two-line')].find((r) => r.querySelector('.name')?.textContent === ${q(c.name)}).querySelector('.second-line').textContent`);
    report(`${c.name}: phone second line carries the Folder size`, line.includes(c.size), line);
    await page.send("Emulation.setDeviceMetricsOverride", DESKTOP);
  },
  // The page fetches the pictures itself and shows them as object URLs (`thumb-loader.ts`), so the size is in the requests, not in `src`.
  async thumbnails(page, c) {
    await page.goto(config.base);
    await page.waitFor("the Query field", `!!document.querySelector('input[aria-label="Search files…"]')`);
    await page.eval(`document.querySelector('input[aria-label="Search files…"]').focus()`);
    await page.type(c.name);
    const before = page.requests.length;
    const fetched = (size) => page.requests.slice(before).filter((r) => size.test(r.url) && r.status === 200).map((r) => r.url);
    const small = /\/thumbnail\?path=.*&size=128$/;
    const large = /\/thumbnail\?path=.*&size=(256|512)$/;
    await page.eval(`[...document.querySelectorAll('.segmented button')].find((b) => b.textContent === 'Thumbnails').click()`);
    await page.waitFor("a thumbnail", `document.querySelector('.thumb-image.loaded img')?.naturalWidth > 0`);
    const src = await page.eval(`document.querySelector('.thumb-image img').src`);
    report(`${c.name}: Thumbnails view loads its images from the thumbnail endpoint`, src.startsWith("blob:") && fetched(small).length > 0 && fetched(large).length === 0, JSON.stringify(fetched(/\/thumbnail\?/)));
    // the slider at its largest asks for a larger bucket and shows that picture
    await page.eval(`(() => { const r = document.querySelector('input[type=range]'); r.value = r.max; r.dispatchEvent(new Event('change', { bubbles: true })); })()`);
    await page.waitFor("another picture", `(() => { const i = document.querySelector('.thumb-image img'); return i?.src.startsWith('blob:') && i.src !== ${q(src)} && i.naturalWidth > 0; })()`);
    report(`${c.name}: the slider changes the thumbnail bucket`, fetched(large).length > 0, JSON.stringify(fetched(large)));
  },
};

try {
  for (const session of config.sessions) {
    const page = await browser.newPage();
    await page.init();
    await signIn(page, session);
    for (const c of session.checks) {
      try {
        if (c.kind !== "thumbnails" && c.kind !== "phoneRow") await previewOf(page, c.name);
        await checks[c.kind](page, c);
      } catch (e) {
        report(`${c.name} (${c.kind})`, false, String(e.message ?? e).split("\n")[0]);
      }
    }
    await page.drainViolations();
    const csp = page.problems.filter((p) => /Content Security Policy/i.test(p));
    report(`${session.user}: no CSP violations`, page.violations.length === 0 && csp.length === 0, JSON.stringify([...page.violations, ...csp]));
    // nothing else may go wrong in the page either; a refused preview is a logged 403 by design
    const other = page.problems.filter((p) => !/Content Security Policy/i.test(p) && !/willReadFrequently/.test(p) && !/401.*\/api\/v1\/user$/.test(p) && !(session.expectRefused && /Failed to load resource.*403/.test(p)));
    report(`${session.user}: no console errors or exceptions`, other.length === 0, JSON.stringify(other));
  }
} finally {
  await browser.close();
}
process.exit(failures.length === 0 ? 0 : 1);
