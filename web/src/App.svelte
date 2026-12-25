<script lang="ts">
  import { onMount, setContext } from "svelte";
  import { baseUrl, routeOf, serverKey } from "./lib/base";
  import { accessExpired } from "./lib/access";
  import { loadSession, PublicUrlCache, setAdminPassword, signIn, type Session, type SignInKind } from "./lib/bootstrap";
  import { fetchServerInfo } from "./lib/http";
  import { navigate } from "./lib/navigate";
  import { SESSION_LOST, clearLoginStarted, loginRecentlyStarted, markLoginStarted, oidcLoginUrl, signInEntry, signInErrorOf, signedOutOf, ssoMessageId } from "./lib/oidc-sign-in";
  import { copyText } from "./lib/clipboard";
  import { Host } from "./lib/host";
  import { page, setLanguage, t } from "./lib/i18n.svelte";
  import { render } from "./lib/messages";
  import { configChangedPart, settingsEventFor } from "./lib/server-events";
  import { TunnelWatch } from "./lib/tunnel.svelte";
  import { showCopyToast } from "./lib/toast.svelte";
  import { UpdateEnds } from "./lib/update-ends";
  import { AdminResponses } from "./lib/admin-responses";
  import { SettingsHost } from "./lib/settings-host";
  import { SMALL_SCREEN_QUERY } from "./lib/media";
  import { samePrincipal, type Principal } from "./lib/principal";
  import { HashWriter, joinFragments, restorableFragment } from "./lib/window-hash";
  import { NavigationHistory } from "./lib/navigation-history";
  import { PHONE_QUERY, buildPlatform, buildSettingsPlatform, canSearchLocally, isMetered } from "./lib/platform";
  import { localFor } from "./lib/local/browser";
  import { LocalState } from "./lib/storage";
  import { SERVER_API, type ServerApi } from "./lib/server-api";
  import type { FollowedHitLink, Message, SettingsCategory, SettingsViewState, TransformPresetChoice, ViewState } from "./lib/types";
  import { createModel, createSettingsModel, hitLinkRoute, loadTransformPresets } from "./lib/wasm";
  import LinkInvalid from "./components/LinkInvalid.svelte";
  import Search from "./components/Search.svelte";
  import Settings from "./components/Settings.svelte";
  import Setup from "./components/Setup.svelte";
  import SignIn from "./components/SignIn.svelte";
  import Toast from "./components/Toast.svelte";

  const base = baseUrl();
  // Theme, language, view settings, Remap rules and the Details column widths are one set for every viewer; History and local Saved searches are the viewer's own (`own`).
  const local = new LocalState(localStorage, new URL(base).pathname);
  let own = local;
  // The Hit link a Guest followed: back in the address when the Guest is sent to sign in, so that signing in lands on the Hit.
  let heldLink: string | null = null;
  const doFetch: typeof fetch = (...args) => fetch(...args);
  setContext<ServerApi>(SERVER_API, { fetch: doFetch, base, onSignedOut: () => signedOut() });
  // The Window state of the open window lives in the address's hash: the two models' parts, written once the window is quiet.
  const timers = { setTimeout: (fn: () => void, ms: number) => window.setTimeout(fn, ms), clearTimeout: (h: unknown) => window.clearTimeout(h as number) };
  const hashWriter = new HashWriter({ location, history, ...timers });
  // Who the window that wrote the hash was for (null: none yet in this page); another principal's window is not restored from it.
  let hashOwner: Principal | null = null;
  // Each change of the search window that Back should undo is an entry of the Navigation history (see `NavigationHistory`).
  const navigation = new NavigationHistory({ location, history });
  // The window is being opened or taken to an entry: its depth is recorded, not stepped on.
  let navigatingToEntry = false;
  // The first boot of this page is its load (a later one is a resync or a sign-in).
  let loadBooted = false;
  let searchPart = "";
  let settingsPart = "";
  // A sign-out is under way: the window's views no longer write the hash.
  let leaving = false;
  /** The search window is `depth` deep: a new entry, a step back, or the current entry told of it. */
  function stepTo(depth: number) {
    if (navigatingToEntry || leaving || onSettings || hashOwner === null) return;
    navigation.step(depth, joinFragments(searchPart, settingsPart), hashOwner, () => hashWriter.flush());
  }
  function windowChanged() {
    // on the way back to the dialog's entry the address is another entry's
    if (leaving || navigation.returningToSettings) return;
    hashWriter.update(joinFragments(searchPart, settingsPart));
  }

  let screen = $state<"loading" | "sign-in" | "setup" | "error" | "access-expired" | "link-invalid" | "ready">("loading");
  // How the User of the open window is signed in (Cloudflare Access offers "Sign in as another user", and can end under the page).
  let signInKind = $state<SignInKind | null>(null);
  // The sign-in page was asked for by a User who is signed in already: it offers the way back.
  let canGoBack = $state(false);
  // The notice a sign-out leaves for the window that follows it; and the held Cloudflare Access logout ("Continue to sign out").
  let carried: { id: string; text: string } | null = null;
  let continueSignOut = $state<(() => void) | null>(null);
  let signInFailure = $state<{ retryAfter: number | null } | null>(null);
  // The Admin has no password yet (`server-info.setup_required`, read each time the sign-in page is about to show).
  let setupRequired = $state(false);
  // After a sign-out or a failed OIDC sign-in the web UI does not go to the provider by itself (it would sign the User straight back in).
  let holdRedirect = false;
  let ssoError = $state<string | null>(null);
  let ssoButton = $state(false);
  let setupFailure = $state<"token" | "other" | null>(null);
  let view = $state.raw<ViewState | null>(null);
  let notice = $state<{ id: string; text: string } | null>(null);
  // Each boot() takes a number; a boot that is no longer the latest drops what it fetched.
  let bootId = 0;
  const updateEnds = new UpdateEnds();

  function tell(message: Message) {
    notice = { id: message.id, text: render(page.language, message) };
  }
  let host = $state.raw<Host | null>(null);
  // The Server's Public URL for the Hit links Copy link copies; read at boot and again when the Server says settings changed.
  const publicUrl = new PublicUrlCache(doFetch, base);
  /** The Tunnel's state, read for the Admin only; the event stream says when it changed. */
  const tunnel = new TunnelWatch(doFetch, base);
  const watchTunnel = (isAdmin: boolean) => (isAdmin ? void tunnel.refresh() : tunnel.clear());
  let settingsHost = $state.raw<SettingsHost | null>(null);
  const adminResponses = new AdminResponses();
  let settingsView = $state.raw<SettingsViewState | null>(null);
  let settingsDialog = $state.raw<ReturnType<typeof Settings>>();
  // The signed-in User administers this Server (Tools has "Add a folder…").
  let admin = $state(false);
  let transformPresets = $state.raw<TransformPresetChoice[]>([]);
  // The page the client route names: the search window, or the Settings dialog over it (`settings` below the base).
  let onSettings = $state(routeOf(base, location) === "settings");
  // The history entry of the dialog was pushed by this session (or reached with Forward): closing goes back one.
  const server = serverKey(base);

  const chosen = local.language();
  if (chosen) setLanguage(chosen);

  let stopMetered: (() => void) | null = null;
  let stopScreen: (() => void) | null = null;
  let stopColors: (() => void) | null = null;
  // Settings is sending the search window the language in use (see the two `onLanguage`s).
  let fromSettings = false;
  // After a `resync` the Query is run again in the rebuilt window, but only for the principal that typed it.
  let resume: (Principal & { query: string }) | null = null;

  async function boot() {
    const id = ++bootId;
    const firstBoot = !loadBooted;
    loadBooted = true;
    const failed = signInErrorOf(location.search);
    if (failed) {
      // the Server's callback sent the browser back here with the reason; the address is cleaned
      ssoError = failed.code;
      clearLoginStarted(sessionStorage); // the login came back: not a loop
      holdRedirect = true;
      navigation.replaceUrl(location.pathname + failed.search + location.hash);
    }
    const back = signedOutOf(location.search);
    if (back) {
      // the provider sent the browser back after the sign-out: no redirect to it again, the sign-in card with its button
      holdRedirect = true;
      navigation.replaceUrl(location.pathname + back.search + location.hash);
    }
    if (routeOf(base, location) === "sign-in-link-invalid") {
      resume = null;
      dropWindow();
      screen = "link-invalid";
      return;
    }
    screen = "loading";
    canGoBack = false;
    // A Hit link (`open?db=..&path=..`) stays in the address until the window has followed it, so that a sign-in lands on the Hit.
    const linkQuery = routeOf(base, location) === "open" ? location.search : null;
    const [result] = await Promise.all([loadSession(doFetch, base), publicUrl.refresh()]);
    if (id !== bootId) return;
    if (result.state !== "ready") {
      // a page loaded signed out on an entry a window of this web UI wrote shows nothing of it (an entry that records no
      // principal, an OIDC return or a typed address, keeps its hash: signing in lands on it)
      if (firstBoot && result.state !== "error" && navigation.recordsPrincipal()) navigation.replacePlain(new URL("", base));
      dropWindow(); // a resync can end here: the old window must not keep running behind the screen
      // a failed load keeps the Query for the Retry; open() still checks the principal
      if (result.state !== "error") resume = null;
      // behind Cloudflare Access an ended sign-in looks like a Server that is down: it needs a reload, not a retry
      if (result.state === "error" && (await accessExpired(doFetch, base))) {
        if (id === bootId) screen = "access-expired";
        return;
      }
      if (id !== bootId) return;
      // Signed out, the model's route for a Hit link is the sign-in page; the address is left alone, so signing in lands on the Hit.
      if (result.state === "sign-in") showSignIn({ setup: result.setupRequired, oidc: result.oidc });
      else screen = result.state;
      return;
    }
    if (result.session.viewer === "user") clearLoginStarted(sessionStorage);
    // a failed sign-in the address told of, for the window that opens (a Guest's)
    const signInFailed = ssoError;
    releaseRedirect();
    let followed: FollowedHitLink | null = null;
    const access = result.session.viewer === "guest" ? "guest" : "user";
    // a Guest's link is kept for the sign-in the model may ask for when the search settles without the Hit
    heldLink = linkQuery !== null && access === "guest" ? linkQuery : null;
    if (linkQuery !== null) {
      followed = await hitLinkRoute(linkQuery, access, result.session.sources.map((s) => s.id));
      if (id !== bootId) return;
      if (followed.route === "sign_in") {
        // the Guest cannot see the Hit: signing in comes first
        resume = null;
        dropWindow();
        signInFailure = null;
        await signInScreen(id);
        return;
      }
    }
    await open(result.session, id, followed);
    if (signInFailed !== null && id === bootId) notice = { id: "sso-failed", text: t(ssoMessageId(signInFailed)) };
  }

  /** `server-info` with a time limit: a read that hangs counts as a failed one (`null`). */
  async function readServerInfo() {
    let timer: number | undefined;
    const limit = new Promise<null>((resolve) => (timer = window.setTimeout(() => resolve(null), 5000)));
    try {
      return await Promise.race([fetchServerInfo(doFetch, base), limit]);
    } finally {
      window.clearTimeout(timer);
    }
  }

  /** The sign-in page, or the setup page while the Admin has no password. */
  /** An explicit sign-in is asked for: the redirect is allowed again. */
  function releaseRedirect() {
    holdRedirect = false;
    ssoError = null;
  }

  /** Leaves for the OIDC provider, noting it so that a sign-in that does not stick is not retried for ever. */
  function startOidcLogin() {
    markLoginStarted(sessionStorage, Date.now());
    navigate(oidcLoginUrl(base, location));
  }

  /** `form`: the password form is wanted whatever the Server's methods are (the Admin's, after a setup). */
  function showSignIn({ setup, oidc = false, form = false }: { setup: boolean; oidc?: boolean; form?: boolean }) {
    // a login started a moment ago that ends signed out again (the cookie did not stick) must not start another
    const unstuck = oidc && !holdRedirect && loginRecentlyStarted(sessionStorage, Date.now());
    const entry = signInEntry({ setupRequired: setup, oidc: oidc && !form, search: location.search, holdRedirect: holdRedirect || unstuck });
    if (entry === "redirect") {
      screen = "loading";
      startOidcLogin();
      return;
    }
    if (unstuck) ssoError ??= SESSION_LOST;
    setupRequired = setup;
    setupFailure = null;
    signInFailure = null;
    ssoButton = entry === "button";
    screen = setup ? "setup" : "sign-in";
  }

  /** Reads `setup_required` afresh (no boot ran: what an earlier boot knew may be stale) and shows the page for it. */
  async function signInScreen(id: number) {
    screen = "loading";
    const info = await readServerInfo();
    if (id !== bootId) return;
    showSignIn({ setup: info?.setupRequired === true, oidc: info?.signInMethods.includes("oidc") === true });
  }

  function dropWindow() {
    hashWriter.cancel();
    searchPart = settingsPart = "";
    teardown();
    host = null;
    settingsHost = null;
    view = null;
    settingsView = null;
  }

  /** Moves between the search window and the Settings dialog; the Server serves the same bundle for both paths. */
  function goTo(settings: boolean, category: SettingsCategory | null = null) {
    if (settings && !onSettings) {
      hashWriter.flush(); // the dialog's entry carries the window as it is now
      navigation.pushSettings(new URL("settings", base).toString() + location.hash);
    } else if (!settings && onSettings) {
      // Closing takes back the entry pushed over the search window (marked in its state), so that Back does not open
      // Settings again; an entry without the mark (a page loaded at the route) has no search window before it: that one is pushed.
      // Closed on the way back to the dialog's entry (a Save finished): `popped` goes on from there.
      if (!navigation.returningToSettings) {
        if (navigation.isSettingsOverSearch()) navigation.goBack();
        else navigation.pushPlain(new URL("", base).toString());
      }
      // History may have been cleared in the Settings dialog
      host?.send({ HistoryLoaded: own.history() });
    }
    // a dialog opened again starts at the category asked for, or the first
    if (settings) settingsHost?.send({ SettingsOpened: { category } });
    else if (onSettings) settingsHost?.send("SettingsClosed");
    onSettings = settings;
  }

  function teardown() {
    navigation.endReturn();
    stopMetered?.();
    stopMetered = null;
    stopScreen?.();
    stopScreen = null;
    stopColors?.();
    stopColors = null;
    host?.close();
    settingsHost?.close();
  }

  async function open(session: Session, id: number, followed: FollowedHitLink | null = null) {
    // the Window state the address holds, for a window that is not the one a Hit link leads to
    const mine = hashOwner === null || samePrincipal(hashOwner, session);
    // an entry recorded for another principal restores nothing, and its address goes
    const foreign = followed === null && !navigation.restorableFor({ viewer: session.viewer, username: session.username });
    if (foreign) {
      navigation.replacePlain(new URL("", base));
      onSettings = false;
    }
    const route = routeOf(base, location);
    const restoring = followed === null && mine && !foreign ? restorableFragment(route, location.hash) : "";
    const onSettingsRoute = route === "settings";
    // nothing of the window before (another principal's Hits, Saved searches, History) stays on screen
    view = null;
    settingsView = null;
    const platform = buildPlatform({
      navigator,
      timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone ?? null,
      serverName: session.serverName,
      viewer: session.viewer,
      user: session.username,
      oidcAccount: session.oidcAccount,
      // from the Databases list the session was built on; a 403 stays the final "no"
      contentPermission: session.contentPermission,
      phone: window.matchMedia?.(PHONE_QUERY).matches ?? false,
      chosenLanguage: local.language(),
      historyLimit: local.preferences().history_limit,
      // a Guest has no User id to key the stored data by: the model offers them none either way
      localSearch: session.username !== null && canSearchLocally({ Worker: window.Worker, WebAssembly: window.WebAssembly, storage: navigator.storage }),
    });
    setLanguage(platform.language);
    const model = await createModel(session.sources, platform);
    if (id !== bootId) return;
    // The old window goes right before the new one takes its place.
    const settingsModel = await createSettingsModel(
      buildSettingsPlatform({ navigator, server, admin: session.admin, viewer: session.viewer, localSearch: platform.local_search }),
    );
    const presets = await loadTransformPresets();
    if (id !== bootId) return;
    teardown();
    hashOwner = { viewer: session.viewer, username: session.username };
    leaving = false;
    // only now: until the old window is gone, a popstate must still read and write its principal's History
    own = local.as(session.viewer);
    transformPresets = presets;
    admin = session.admin;
    signInKind = session.signIn;
    watchTunnel(admin);
    notice = carried;
    carried = null;
    continueSignOut = null;
    host = new Host(
      model,
      {
        fetch: doFetch,
        base,
        state: own,
        contentPermission: platform.content_permission,
        databases: session.sources.map((s) => s.id),
        publicUrl: () => publicUrl.current(),
        onEventsReopened() {
          void publicUrl.refresh();
          if (admin) void tunnel.refresh();
        },
        clipboard: { copy: (text) => copyText(text).then((ok) => (showCopyToast(ok), ok)) },
        download(url, filename) {
          const a = document.createElement("a");
          a.href = url;
          a.download = filename;
          document.body.appendChild(a);
          a.click();
          a.remove();
        },
        ...timers,
        now: () => Math.floor(Date.now() / 1000),
        eventSource: (url) => new EventSource(url),
        onView(v) {
          view = v;
          searchPart = v.window_state;
          stepTo(v.navigation_depth);
          windowChanged();
        },
        onNotice: tell,
        onNoticeEnd: (id) => {
          if (notice?.id === id) notice = null;
        },
        onLanguage(language) {
          setLanguage(language);
          // A pick in the header is a choice, and Settings stores it; what Settings itself sent here is not.
          if (!fromSettings) settingsHost?.send({ LanguageChosen: language });
        },
        onOpenSettings: (category) => goTo(true, category),
        onOpenAddFolder(folderServer) {
          // the dialog opens on Indexed folders, with the wizard over it
          goTo(true, "IndexedFolders");
          settingsHost?.send({ FolderWizardOpened: { server: folderServer, edit: null } });
        },
        onAddWebLink(linkServer, prefix) {
          // the dialog opens at the Web links, then the model adds the own row for the folder
          goTo(true, "WebLinks");
          settingsHost?.send({ OwnWebLinkRequested: { server: linkServer, prefix } });
        },
        onAdminChanged(now) {
          admin = now;
          watchTunnel(now);
          settingsHost?.send({ ServerAdminChanged: { server, admin: now } });
        },
        onSignedOut: signedOut,
        beforeSignOut: forgetWindow,
        signIn: session.signIn,
        navigate,
        accessExpired: () => accessExpired(doFetch, base),
        onAccessExpired: accessEnded,
        onContinueSignOut: (proceed) => (continueSignOut = proceed),
        onSignIn: () => signInRequested(),
        onSignInForHitLink: () => signInRequested(true),
        onSessionChanged() {
          resume = null; // another principal's Query is not run
          // a sign-out that could not delete the local data still says so in the window that comes back
          carried = notice?.id === "local-data-not-deleted" ? notice : null;
          void boot();
        },
        watchVisible(callback) {
          const seen = () => {
            if (document.visibilityState === "visible") callback();
          };
          document.addEventListener("visibilitychange", seen);
          window.addEventListener("focus", seen);
          return () => {
            document.removeEventListener("visibilitychange", seen);
            window.removeEventListener("focus", seen);
          };
        },
        updateEnds,
        local: localFor(base, session.username, platform.time_zone, doFetch),
        onServerEvent(name, data, now) {
          if (configChangedPart(name, data) === "settings") void publicUrl.refresh();
          if (admin) void tunnel.onServerEvent(name, data);
          const event = settingsEventFor(name, data, server, now);
          if (event) settingsHost?.send(event);
        },
        onResync(query) {
          hashWriter.flush(); // the hash must not be older than the Query that is run again
          resume = { query, viewer: session.viewer, username: session.username };
          void boot();
        },
      },
      platform.time_zone,
    );
    settingsHost = new SettingsHost(settingsModel, {
      fetch: doFetch,
      base,
      state: own,
      onView(next) {
        settingsView = next;
        settingsPart = next.window_state;
        windowChanged();
        // the colours in use: the theme resolved against the browser's preference, by the model
        document.documentElement.dataset.scheme = next.appearance.color_scheme.toLowerCase();
      },
      onLanguage(language) {
        setLanguage(language);
        // the search window follows without its pick coming back to Settings as a choice (it would pin a followed language)
        fromSettings = true;
        try {
          host?.send({ LanguageChosen: language });
        } finally {
          fromSettings = false;
        }
      },
      onPreferences(preferences) {
        if (preferences.history_limit !== null) host?.send({ HistoryLimitChanged: preferences.history_limit });
      },
      onHistoryCleared: () => host?.send({ HistoryLoaded: [] }),
      onNotice: tell,
      updateEnds,
      onRemapRules: (remapServer, rules) => host?.send({ RemapRulesChanged: { server: remapServer, rules } }),
      onSignedOut: signedOut,
      onSignIn: () => signInRequested(),
      onClose: () => {
        if (onSettings) goTo(false);
      },
      guest: session.viewer === "guest",
      responses: adminResponses,
    });
    // the browser's colours first, so the first view has the right scheme
    const colors = window.matchMedia?.("(prefers-color-scheme: dark)");
    const colorsChanged = () => settingsHost?.send({ OsColorSchemeChanged: colors?.matches ? "Dark" : "Light" });
    colorsChanged();
    settingsHost.start();
    // a page loaded on /settings opens on the category the hash names (not `SettingsOpened`, which would reset it)
    if (onSettingsRoute) {
      navigation.rememberSettingsEntry();
      settingsHost.send({ WindowStateRestored: { state: restoring } });
    }
    colors?.addEventListener?.("change", colorsChanged);
    stopColors = () => colors?.removeEventListener?.("change", colorsChanged);
    screen = "ready";
    const same = followed === null && samePrincipal(resume, session);
    navigatingToEntry = true;
    host.start({ admin: session.admin, guest: session.viewer === "guest", username: session.username, query: same && restoring === "" ? resume!.query : "", restore: restoring });
    resume = null;
    if (followed) {
      host.send(followed.route === "open" && followed.link ? { HitLinkFollowed: { link: followed.link } } : "HitLinkGone");
      // followed: a later boot (a resync, a sign-out and in) must not follow it again
      navigation.replacePlain(new URL("", base));
    }
    // the entry the window opened on records how deep the window is; later views step from there
    const shown = view as ViewState | null;
    if (shown && hashOwner) navigation.adopt(shown.navigation_depth, hashOwner);
    navigatingToEntry = false;
    // a small screen starts on the results; the model keeps that to this session and ignores it on a phone (sheets)
    if (window.matchMedia?.(SMALL_SCREEN_QUERY).matches) host.send("PanesStartClosed");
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

  /** The Guest asked to sign in: the window goes, so nothing of it stays visible to the User who signs in. */
  function signInRequested(forHitLink = false) {
    bootId++;
    resume = null;
    dropWindow();
    signInFailure = null;
    // only the sign-in the link asked for leads back to it; the Guest's own "Sign in" does not
    if (forHitLink && heldLink !== null) navigation.replacePlain(new URL("open" + heldLink, base));
    heldLink = null;
    releaseRedirect();
    void signInScreen(bootId);
  }

  /** Cloudflare Access ended under the open window: the page offers to reload, which leads to Cloudflare's login. */
  function accessEnded() {
    bootId++;
    resume = null;
    dropWindow();
    screen = "access-expired";
  }

  /** "Sign in as another user" (Cloudflare Access): the normal sign-in page, with the way back. */
  function signInAsAnother() {
    signInRequested();
    canGoBack = true;
  }

  /** An explicit sign-out: the next to sign in in this tab must not find this window's Query in the address. */
  function forgetWindow() {
    leaving = true;
    hashWriter.cancel();
    hashOwner = null;
    navigation.replacePlain(new URL("", base));
  }

  /** The session is over (a sign-out, or a 401): an ended session keeps the hash, so that signing in again lands on the same window. */
  function signedOut() {
    holdRedirect = true;
    bootId++; // a boot still waiting must not bring the window back
    resume = null;
    dropWindow();
    void signInScreen(bootId);
  }

  onMount(() => {
    void boot();
    /**
     * Closing the dialog now would lose something, or it is asking already: the model's words, as for Esc. A resync takes the dialog
     * off the page while its view stays: there is nobody to ask then.
     */
    const closingAsks = () => !!settingsDialog && !!settingsView && (settingsView.footer.button === "Save" || settingsView.footer.saving !== null || settingsView.close_question !== null);
    /** On the way back to the dialog's entry, an entry was reached: another step, or there. */
    const returnReached = () => {
      // not there yet: Back jumped several entries, or was pressed again
      if (routeOf(base, location) !== "settings") return navigation.returnToSettings();
      navigation.endReturn();
      // it may be another Settings entry than the one left
      navigation.rememberSettingsEntry();
      if (!onSettings) return navigation.leaveSettings();
      windowChanged();
      settingsDialog?.dismiss();
    };
    // a page back from the back/forward cache raises no `popstate` for a step that never landed
    const pageShown = (e: PageTransitionEvent) => {
      if (e.persisted && navigation.returningToSettings) returnReached();
    };
    const popped = () => {
      if (navigation.returningToSettings) return returnReached();
      const wentBack = navigation.takeOwnBack();
      const route = routeOf(base, location);
      // Back or Forward out of a dialog with something pending: nothing changes, the app returns to its entry and asks there
      if (!wentBack && onSettings && route !== "settings" && host !== null && hashOwner !== null && closingAsks()) {
        hashWriter.cancel(); // what is pending belongs to the dialog's entry; it is written there
        navigation.returnToSettings();
        return;
      }
      // the entry now shows the window as it is: it records the window's depth, and its address takes what the window shows
      const takeWindow = () => {
        if (view && hashOwner) navigation.adopt(view.navigation_depth, hashOwner);
        windowChanged();
      };
      if (host === null || hashOwner === null) {
        // no window (signed out): an entry with a Window state in it shows nothing, and its address goes
        if (!navigation.restorableFor(null)) navigation.replacePlain(new URL("", base));
      } else if (route === "" || route === "settings") {
        if (!navigation.restorableFor(hashOwner)) {
          // another principal's entry: nothing of it is restored; the entry takes the window shown now
          navigation.replacePlain(new URL("", base));
          takeWindow();
        } else if (route === "" && !onSettings && !wentBack) {
          // Back or Forward between two entries of the search window: the model takes the entry's Window state
          navigatingToEntry = true;
          try {
            host.send({ WindowStateNavigated: { state: restorableFragment(route, location.hash) } });
          } finally {
            navigatingToEntry = false;
          }
          takeWindow();
        } else if (wentBack) {
          takeWindow();
        }
      }
      const entering = routeOf(base, location) === "settings";
      if (entering) navigation.rememberSettingsEntry();
      if (entering && !onSettings) {
        // a dialog entered with Forward starts at the first category, as any open does
        settingsHost?.send({ SettingsOpened: { category: null } });
      }
      if (!entering) {
        if (onSettings) {
          host?.send({ HistoryLoaded: own.history() });
          settingsHost?.send("SettingsClosed");
        }
      }
      onSettings = entering;
    };
    window.addEventListener("popstate", popped);
    window.addEventListener("pageshow", pageShown);
    return () => {
      window.removeEventListener("popstate", popped);
      window.removeEventListener("pageshow", pageShown);
      bootId++; // a boot still waiting must not open a window after the page is gone
      teardown();
      hashWriter.cancel();
    };
  });

  async function submit(username: string, password: string) {
    signInFailure = null;
    const result = await signIn(doFetch, base, username, password);
    if (result.ok) await boot();
    else signInFailure = { retryAfter: result.retryAfter };
  }

  async function setup(token: string, password: string) {
    const id = bootId; // another screen (a sign-in, a sign-out) taking over ends this setup
    setupFailure = null;
    signInFailure = null;
    const set = await setAdminPassword(doFetch, base, token, password);
    if (id !== bootId) return;
    if (!set.ok) {
      setupFailure = set.reason;
      if (set.reason === "token") {
        // set elsewhere meanwhile: then the sign-in page, else the page stays with what was typed
        const info = await readServerInfo();
        if (id === bootId && info?.setupRequired === false) showSignIn({ setup: false, form: true });
      }
      return;
    }
    // the same path as a normal sign-in, as the Admin; if only that fails, the password exists: the sign-in page
    const result = await signIn(doFetch, base, "admin", password);
    if (id !== bootId) return;
    if (result.ok) await boot();
    else {
      showSignIn({ setup: false, form: true });
      signInFailure = { retryAfter: result.retryAfter };
    }
  }
</script>

<Toast />

{#if screen === "loading"}
  <p class="center">{t("ui-loading")}</p>
{:else if screen === "error"}
  <main class="card">
    <p role="alert">{t("ui-load-failed")}</p>
    <button type="button" class="accent" onclick={boot}>{t("ui-retry")}</button>
  </main>
{:else if screen === "sign-in"}
  <SignIn onsubmit={submit} failure={signInFailure} notice={notice?.text ?? null} sso={ssoButton ? { error: ssoError, start: startOidcLogin } : null} onsetup={setupRequired ? () => showSignIn({ setup: true, form: true }) : null} onback={canGoBack ? () => void boot() : null} />
{:else if screen === "access-expired"}
  <main class="card">
    <p role="alert">{t("ui-access-expired")}</p>
    <button type="button" class="accent" onclick={() => location.reload()}>{t("ui-reload")}</button>
  </main>
{:else if screen === "setup"}
  <Setup onsubmit={setup} onsignin={() => ((signInFailure = null), (screen = "sign-in"))} failure={setupFailure} notice={notice?.text ?? null} />
{:else if screen === "link-invalid"}
  <LinkInvalid />
{:else if view && host}
  <Search {view} {host} {base} {admin} {local} notice={onSettings && settingsView ? null : (notice?.text ?? null)} ondismiss={() => (notice = null)} noticeAction={continueSignOut && notice?.id === "local-data-not-deleted-access" ? { label: t("ui-continue-sign-out"), run: continueSignOut } : null} modal={onSettings && !!settingsView} onanother={signInKind === "cloudflare_access" ? signInAsAnother : null} />
  {#if onSettings && settingsView && settingsHost}
    <Settings
      bind:this={settingsDialog}
      view={settingsView}
      {server}
      send={(e) => settingsHost?.send(e)}
      marks={settingsHost.marks}
      notice={notice?.text ?? null}
      ondismiss={() => (notice = null)}
      responses={adminResponses}
      {transformPresets}
      {tunnel}
      search={{ view, send: (e) => host?.send(e) }}
    />
  {/if}
{/if}
