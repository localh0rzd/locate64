// A small Chrome DevTools Protocol client over Node's own WebSocket: no
// browser-automation dependency. Finds a Chrome/Chromium, starts it headless
// with a throwaway profile and talks to it.
import { spawn } from "node:child_process";
import { existsSync, readdirSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

/** The size of a desktop window: below 1024 px the sidebar and the Preview pane start closed. */
export const DESKTOP = { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false };

/** `LOCATE64_CHROME`, else a Chrome/Chromium on PATH or in Playwright's cache; null when none. */
export function findChrome() {
  if (process.env.LOCATE64_CHROME) return process.env.LOCATE64_CHROME;
  const path = (process.env.PATH ?? "").split(":");
  for (const name of ["chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "chrome", "chrome-headless-shell"]) {
    for (const dir of path) if (dir !== "/snap/bin" && existsSync(join(dir, name))) return join(dir, name);
  }
  const cache = join(process.env.PLAYWRIGHT_BROWSERS_PATH ?? join(homedir(), ".cache", "ms-playwright"));
  if (existsSync(cache)) {
    for (const dir of readdirSync(cache).sort().reverse()) {
      const candidate = join(cache, dir, "chrome-linux64", "chrome");
      if (dir.startsWith("chromium-") && existsSync(candidate)) return candidate;
    }
  }
  return null;
}

export async function launch(chrome, profileDir) {
  const args = [
    "--headless=new",
    "--remote-debugging-port=0",
    `--user-data-dir=${profileDir}`,
    "--disable-gpu",
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-extensions",
    "--autoplay-policy=no-user-gesture-required",
    "about:blank",
  ];
  if (process.getuid?.() === 0) args.push("--no-sandbox");
  const child = spawn(chrome, args, { stdio: ["ignore", "ignore", "pipe"] });
  const wsUrl = await new Promise((resolve, reject) => {
    let seen = "";
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
      reject(new Error(`Chrome did not start: ${seen}`));
    }, 30_000);
    child.stderr.on("data", (d) => {
      seen += d;
      const m = /DevTools listening on (ws:\/\/\S+)/.exec(seen);
      if (m) {
        clearTimeout(timer);
        resolve(m[1]);
      }
    });
    child.on("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`Chrome exited (${code}): ${seen}`));
    });
  });
  const ws = new WebSocket(wsUrl);
  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = () => {
      child.kill("SIGKILL");
      reject(new Error("cannot connect to Chrome"));
    };
  });
  return new Browser(child, ws);
}

export class Browser {
  #next = 1;
  #pending = new Map();
  #listeners = new Set();
  constructor(child, ws) {
    this.child = child;
    this.ws = ws;
    const failAll = (why) => {
      this.dead = why;
      for (const p of this.#pending.values()) p.reject(new Error(`${p.method}: ${why}`));
      this.#pending.clear();
    };
    ws.onclose = () => failAll("the connection to Chrome closed");
    child.on("exit", () => failAll("Chrome exited"));
    ws.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (message.id !== undefined) {
        const p = this.#pending.get(message.id);
        this.#pending.delete(message.id);
        if (message.error) p?.reject(new Error(`${p.method}: ${message.error.message}`));
        else p?.resolve(message.result);
      } else for (const l of this.#listeners) l(message);
    };
  }
  /** Sends a command; rejects when Chrome goes away or does not answer within 30 s. */
  send(method, params = {}, sessionId) {
    const id = this.#next++;
    return new Promise((resolve, reject) => {
      if (this.dead) return reject(new Error(`${method}: ${this.dead}`));
      const timer = setTimeout(() => {
        this.#pending.delete(id);
        reject(new Error(`${method}: no answer from Chrome in 30 s`));
      }, 30_000);
      this.#pending.set(id, {
        method,
        resolve: (v) => (clearTimeout(timer), resolve(v)),
        reject: (e) => (clearTimeout(timer), reject(e)),
      });
      this.ws.send(JSON.stringify({ id, method, params, sessionId }));
    });
  }
  on(listener) {
    this.#listeners.add(listener);
  }
  /** A page in its own browser context (its own cookies). */
  async newPage() {
    const { browserContextId } = await this.send("Target.createBrowserContext");
    const { targetId } = await this.send("Target.createTarget", { url: "about:blank", browserContextId });
    const { sessionId } = await this.send("Target.attachToTarget", { targetId, flatten: true });
    return new Page(this, sessionId);
  }
  async close() {
    try {
      this.ws.close();
    } catch {}
    this.child.kill("SIGKILL");
  }
}

export class Page {
  constructor(browser, sessionId) {
    this.browser = browser;
    this.sessionId = sessionId;
    /** Network facts about every request: url, request headers, response status. */
    this.requests = [];
    /** Console errors and warnings, and CSP violations the page reports. */
    this.problems = [];
    /** CSP violations, reported by every document the page has had. */
    this.violations = [];
  }
  send(method, params) {
    return this.browser.send(method, params, this.sessionId);
  }
  async init() {
    this.browser.on((m) => {
      if (m.sessionId !== this.sessionId) return;
      const p = m.params;
      if (m.method === "Network.requestWillBeSent") {
        const r = this.#request(p.requestId);
        r.url = p.request.url;
        Object.assign(r.headers, p.request.headers);
      }
      if (m.method === "Network.requestWillBeSentExtraInfo") Object.assign(this.#request(p.requestId).headers, p.headers);
      if (m.method === "Network.responseReceived") {
        const r = this.#request(p.requestId);
        r.url = p.response.url;
        r.status = p.response.status;
      }
      if (m.method === "Log.entryAdded" && ["error", "warning"].includes(p.entry.level)) this.problems.push(`${p.entry.level}: ${p.entry.text} ${p.entry.url ?? ""}`);
      if (m.method === "Runtime.exceptionThrown") this.problems.push(`exception: ${p.exceptionDetails.exception?.description ?? p.exceptionDetails.text}`);
    });
    this.byId = new Map();
    await Promise.all([this.send("Page.enable"), this.send("Runtime.enable"), this.send("Network.enable"), this.send("Log.enable")]);
    await this.send("Emulation.setDeviceMetricsOverride", DESKTOP);
    // CSP violations are console errors too (`Log.entryAdded`, kept in `problems`
    // across navigations); the page's own event adds the directive. It is drained
    // into `violations` after every check, so a reload does not lose them.
    await this.send("Page.addScriptToEvaluateOnNewDocument", {
      source: `window.__violations = [];
        document.addEventListener("securitypolicyviolation", (e) => window.__violations.push(e.violatedDirective + " " + e.blockedURI), true);`,
    });
  }
  #request(id) {
    let r = this.byId.get(id);
    if (!r) {
      r = { url: "", headers: {}, status: null };
      this.byId.set(id, r);
      this.requests.push(r);
    }
    return r;
  }
  /** Moves what the current document recorded into `violations`. */
  async drainViolations() {
    const found = await this.eval("window.__violations.splice(0)").catch(() => []);
    this.violations.push(...found);
  }
  async goto(url) {
    await this.drainViolations();
    await this.send("Page.navigate", { url });
  }
  async eval(expression) {
    const r = await this.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error(`eval failed: ${r.exceptionDetails.exception?.description ?? r.exceptionDetails.text}\n${expression}`);
    return r.result.value;
  }
  // Not the Rust tests' `until` helper (it cannot be reused from JavaScript): the
  // same shape, a poll with a deadline, but the deadline here also bounds each
  // evaluation (a stuck page cannot outlive it).
  /** Polls `expression` (evaluated in the page) until it is truthy, at most `ms`. */
  async waitFor(what, expression, ms = 30_000) {
    const deadline = Date.now() + ms;
    for (;;) {
      let value;
      try {
        value = await Promise.race([
          this.eval(expression),
          new Promise((_, reject) => setTimeout(() => reject(new Error("evaluation timed out")), Math.max(1, deadline - Date.now()))),
        ]);
      } catch (e) {
        if (this.browser.dead) throw e;
        value = false;
      }
      if (value) return value;
      if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
      await new Promise((r) => setTimeout(r, 50));
    }
  }
  async type(text) {
    await this.send("Input.insertText", { text });
  }
  async press(key, code, vk, text) {
    const base = { key, code, windowsVirtualKeyCode: vk, nativeVirtualKeyCode: vk };
    await this.send("Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", text, ...base });
    await this.send("Input.dispatchKeyEvent", { type: "keyUp", ...base });
  }
}
