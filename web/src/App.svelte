<script lang="ts">
  import { onMount } from "svelte";
  import { baseUrl, routeOf } from "./lib/base";
  import { loadSession, signIn, type Session } from "./lib/bootstrap";
  import { Host } from "./lib/host";
  import { page, setLanguage, t } from "./lib/i18n.svelte";
  import { render } from "./lib/messages";
  import { PHONE_QUERY, buildPlatform, isMetered } from "./lib/platform";
  import { LocalState } from "./lib/storage";
  import type { ViewState } from "./lib/types";
  import { createModel } from "./lib/wasm";
  import LinkInvalid from "./components/LinkInvalid.svelte";
  import Search from "./components/Search.svelte";
  import SignIn from "./components/SignIn.svelte";

  const base = baseUrl();
  const local = new LocalState(localStorage, new URL(base).pathname);
  const doFetch: typeof fetch = (...args) => fetch(...args);

  let screen = $state<"loading" | "sign-in" | "error" | "link-invalid" | "ready">("loading");
  let signInFailure = $state<{ retryAfter: number | null } | null>(null);
  let view = $state.raw<ViewState | null>(null);
  let notice = $state<{ id: string; text: string } | null>(null);
  // Each boot() takes a number; a boot that is no longer the latest drops what it fetched.
  let bootId = 0;
  let host = $state.raw<Host | null>(null);

  const chosen = local.language();
  if (chosen) setLanguage(chosen);

  let stopMetered: (() => void) | null = null;
  let stopScreen: (() => void) | null = null;
  // After a `resync` the Query is run again in the rebuilt window.
  let resumeQuery = "";

  async function boot() {
    const id = ++bootId;
    if (routeOf(base, location) === "sign-in-link-invalid") {
      dropWindow();
      screen = "link-invalid";
      return;
    }
    screen = "loading";
    const result = await loadSession(doFetch, base);
    if (id !== bootId) return;
    if (result.state !== "ready") {
      dropWindow(); // a resync can end here: the old window must not keep running behind the screen
      screen = result.state;
      return;
    }
    await open(result.session, id);
  }

  function dropWindow() {
    teardown();
    host = null;
    view = null;
  }

  function teardown() {
    stopMetered?.();
    stopMetered = null;
    stopScreen?.();
    stopScreen = null;
    host?.close();
  }

  async function open(session: Session, id: number) {
    const platform = buildPlatform({
      navigator,
      timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone ?? null,
      serverName: location.hostname,
      // The Server has no endpoint for the User's `content` Permission yet: ask
      // and let a 403 say no (Download, previews).
      contentPermission: true,
      phone: window.matchMedia?.(PHONE_QUERY).matches ?? false,
      chosenLanguage: local.language(),
    });
    setLanguage(platform.language);
    const model = await createModel(session.sources, platform);
    if (id !== bootId) return;
    // The old window goes right before the new one takes its place.
    teardown();
    notice = null;
    host = new Host(
      model,
      {
        fetch: doFetch,
        base,
        state: local,
        clipboard: { writeText: (text) => navigator.clipboard.writeText(text) },
        download(url, filename) {
          const a = document.createElement("a");
          a.href = url;
          a.download = filename;
          document.body.appendChild(a);
          a.click();
          a.remove();
        },
        setTimeout: (fn, ms) => window.setTimeout(fn, ms),
        clearTimeout: (h) => window.clearTimeout(h as number),
        now: () => Math.floor(Date.now() / 1000),
        eventSource: (url) => new EventSource(url),
        onView: (v) => (view = v),
        onNotice: (message) => (notice = { id: message.id, text: render(page.language, message) }),
        onNoticeEnd: (id) => {
          if (notice?.id === id) notice = null;
        },
        onLanguage: setLanguage,
        onSignedOut() {
          bootId++; // a boot still waiting must not bring the window back
          teardown();
          view = null;
          host = null;
          screen = "sign-in";
        },
        onResync(query) {
          resumeQuery = query;
          void boot();
        },
      },
      platform.time_zone,
    );
    screen = "ready";
    host.start({ admin: session.admin, query: resumeQuery });
    resumeQuery = "";
    const connection = (navigator as any).connection;
    const changed = () => host?.send({ MeteredConnectionChanged: isMetered(navigator) });
    connection?.addEventListener?.("change", changed);
    stopMetered = () => connection?.removeEventListener?.("change", changed);
    // Crossing the phone breakpoint (a rotation, a resized window) is an input to the model; the session carries on.
    const screenQuery = window.matchMedia?.(PHONE_QUERY);
    const crossed = () => host?.send({ PhoneLayoutChanged: screenQuery?.matches ?? false });
    screenQuery?.addEventListener?.("change", crossed);
    stopScreen = () => screenQuery?.removeEventListener?.("change", crossed);
  }

  onMount(() => {
    void boot();
    return teardown;
  });

  async function submit(username: string, password: string) {
    signInFailure = null;
    const result = await signIn(doFetch, base, username, password);
    if (result.ok) await boot();
    else signInFailure = { retryAfter: result.retryAfter };
  }
</script>

{#if screen === "loading"}
  <p class="center">{t("ui-loading")}</p>
{:else if screen === "error"}
  <main class="card">
    <p role="alert">{t("ui-load-failed")}</p>
    <button type="button" onclick={boot}>{t("ui-retry")}</button>
  </main>
{:else if screen === "sign-in"}
  <SignIn onsubmit={submit} failure={signInFailure} />
{:else if screen === "link-invalid"}
  <LinkInvalid />
{:else if view && host}
  <Search {view} {host} {base} notice={notice?.text ?? null} ondismiss={() => (notice = null)} />
{/if}
