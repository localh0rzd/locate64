import { contentPermissionOf, signInKindOf, type SignInKind } from "./bootstrap";
import { apiUrl, databasePath, serverKey } from "./base";
import { JSON_WRITE_HEADERS, WRITE_HEADERS, retryAfterSeconds } from "./http";
import { hitKey, savedKey } from "./ids";
import { ModelRunner } from "./model-runner";
import { keyEvent, type KeyLike } from "./keys";
import { hitLink } from "./links";
import { runServerSearch } from "./search";
import { ThumbLoader, type ObjectUrls } from "./thumb-loader";
import { configChangedPart, SERVER_EVENT_NAMES, modelEventFor } from "./server-events";
import { isSavedSearch, type LocalState } from "./storage";
import type { UpdateEnds } from "./update-ends";
import type { ActionTarget, Language, Message, Model, ModelCommand, ModelEvent, Row, SavedSearch, SettingsCategory, ViewState } from "./types";

export interface EventSourceLike {
  readonly readyState?: number;
  addEventListener(name: string, listener: (event: { data: string }) => void): void;
  close(): void;
}

export interface HostDeps {
  fetch: typeof fetch;
  /** Makes the Thumbnails view's fetched pictures showable; unset: the browser's `URL` (none in a browser without it: tiles keep their placeholder). */
  objectUrls?: ObjectUrls | null;
  /** The base URL (`document.baseURI`); every API call is relative to it. */
  base: string;
  state: LocalState;
  /** Resolves true when the text was copied (it never rejects); the App adapter shows the toast. */
  clipboard: { copy(text: string): Promise<boolean> };
  /** The `content_permission` the model was built with (default: held); changes are sent to it when the Databases list says so. */
  contentPermission?: boolean;
  /** The Databases the window opens with as Sources; a grant elsewhere in the list does not count. Unset: every listed Database. */
  databases?: string[];
  /** The Server's Public URL (`null`: unset), where Hit links point; unset or absent: the browser's address with the base path. */
  publicUrl?(): string | null;
  /** The event stream opened again after a break: state read earlier (the Public URL) may be unknown or stale. */
  onEventsReopened?(): void;
  /** Starts a browser download of `url`. */
  download(url: string, filename: string): void;
  setTimeout(handler: () => void, ms: number): unknown;
  clearTimeout(handle: unknown): void;
  /** Unix seconds. */
  now(): number;
  eventSource?: (url: string) => EventSourceLike;
  onView(view: ViewState): void;
  /** A message for the User that the model has no place for (failed sign-out and the like). */
  onNotice(message: Message): void;
  /** The condition a notice told about is over (the event stream is back): take that notice down. */
  onNoticeEnd?(id: string): void;
  onLanguage(language: Language): void;
  /** The signed-in User became (or stopped being) the Server's Admin while the window was open: the page shows or drops what only an Admin has. */
  onAdminChanged?(admin: boolean): void;
  /** The session is over: signed out, or the Server answered 401. */
  onSignedOut(): void;
  /** The User chose Sign out (before anything is deleted): the page forgets the window's state in the address. */
  beforeSignOut?(): void;
  /** How `GET /api/v1/user` said the User is signed in. Only `cloudflare_access` and `session` change what the Host does. */
  signIn?: SignInKind | null;
  /** Leaves the page for `url` (the Cloudflare Access logout). */
  navigate(url: string): void;
  /**
   * The browser's data could not be deleted before the Cloudflare Access logout: the page says so and offers "Continue to sign
   * out", which calls `proceed`. The Host does not leave the page by itself then.
   */
  onContinueSignOut?(proceed: () => void): void;
  /**
   * Cloudflare Access ended while the page was open (its edge redirects every request to its login, which fails as a network
   * error). Asked when the event stream fails; true means the page offers to reload instead of showing the Server as down.
   */
  accessExpired?(): Promise<boolean>;
  /** `accessExpired` said yes. */
  onAccessExpired?(): void;
  /** The Guest chose Sign in: the page shows the sign-in form. */
  onSignIn?(): void;
  /** A followed Hit link settled for the Guest without the Hit: the page shows the sign-in form, and signing in leads on to the Hit. */
  onSignInForHitLink?(): void;
  /** Settings were asked for (Tools, the gear, Ctrl+, or the User menu): the dialog opens on `category`, or the first one. */
  onOpenSettings?(category: SettingsCategory | null): void;
  /** "Add a folder…" (Tools): Settings opens on Indexed folders with the add-folder wizard open for `server`. */
  onOpenAddFolder?(server: string): void;
  /** "Add a web link for me…" on a folder: the page opens Settings at the Web links with a row for `publishedPath` on `server`. */
  onAddWebLink?(server: string, publishedPath: string): void;
  /**
   * The session is not the one the window was opened for (another tab signed out, in, or as someone else): the page boots
   * again, without the Query. Without it, `onSignedOut` runs.
   */
  onSessionChanged?(): void;
  /** Calls `callback` whenever the page becomes visible again; the returned function stops it. */
  watchVisible?(callback: () => void): () => void;
  /** The Server lost events it cannot replay: reload state from it. `query` is the Query to run again. */
  onResync?(query: string): void;
  /** A Server event arrived (before the search window's model sees it): the page passes it on to Settings. */
  onServerEvent?(name: string, data: unknown, now: number): void;
  /** Shared with Settings: an Update end that both models ask a notice for is told once. */
  updateEnds?: UpdateEnds;
  /**
   * Local search and sync (the Worker with the OPFS Chunk store). Built with the way to send the model an event; absent
   * for the Guest, who has nothing to sync. Signing out deletes what it stored for the User.
   */
  local?: (send: (event: ModelEvent) => void) => LocalHost;
}

/** What the Host asks of the local search controller (`LocalSearch`). */
export interface LocalHost {
  /** Carries out a sync or local-search command; false when the command is not one. */
  handle(command: ModelCommand): boolean;
  /** At start-up: loads the Synced indexes the browser was expected to keep (the model learns of each with `SearchLocallyRestored`). */
  restoreKept(databases?: string[]): Promise<void>;
  /** Deletes everything the signed-in User stored in this browser. Rejects when it cannot in time. */
  wipe(): Promise<void>;
  close(): void;
}

/** What the preview endpoint answers (`GET /api/v1/databases/{db}/preview`), or a stand-in when it cannot. */
export interface PreviewDescriptor {
  kind: string;
  text?: string;
  content_url?: string;
  reason?: string;
  /** With the reason `rate_limited`: seconds until the Server takes the request again. */
  retry_after?: number;
  truncated?: boolean;
  entries?: { name: string; size: number; mtime: number | null; is_dir: boolean }[];
  remaining?: number;
  remaining_exact?: boolean;
  entry_count?: number;
  folder_size?: number;
}

/** What `GET /api/v1/user` answers: the Guest has `guest`, a User has a name and the Admin flag. */
type WhoAmI = { guest?: boolean; username?: string; is_admin?: boolean };

const EVENT_RETRY_FIRST_MS = 2_000;
const EVENT_RETRY_CAP_MS = 60_000;
const EVENT_SOURCE_CLOSED = 2;

/**
 * Runs the model and does what it asks: the host side of the command
 * protocol. It decides nothing; each command maps to one browser or Server
 * call, and the answer goes back as an event.
 */
export class Host extends ModelRunner<ModelCommand> {
  private searches = new Map<string, AbortController>();
  private timers = new Set<unknown>();
  private source: EventSourceLike | null = null;
  private latest: ViewState | null = null;
  private contentPermission: boolean;
  /** The names of the window's Server Sources; unset: every listed Database. */
  private databases: string[] | undefined;
  private refreshing = false;
  private refreshAgain = false;
  private announceAgain = false;
  private opened: { guest: boolean; username: string | null | undefined } = { guest: false, username: undefined };
  private opens = 0;
  private savedReads = 0;
  private savedApplied = 0;
  // Whether the signed-in User is the Admin, as last told to the models.
  private admin = false;
  // An explicit sign-out is under way: a session check answered as the Guest must not boot the Guest over the sign-in page.
  private signingOut = false;
  private stopWatching: (() => void) | null = null;
  private eventAttempts = 0;
  private eventsFailedShown = false;
  private local: LocalHost | null;
  /** The Thumbnails view's pictures, fetched in view order (see `thumb-loader.ts`). */
  readonly thumbnails: ThumbLoader;

  constructor(
    protected model: Model,
    private deps: HostDeps,
    private timeZoneFallback: string | null = null,
  ) {
    super(model);
    this.contentPermission = deps.contentPermission ?? true;
    this.databases = deps.databases;
    this.local = deps.local?.((event) => this.send(event)) ?? null;
    const objectUrls = deps.objectUrls !== undefined ? deps.objectUrls : typeof URL.createObjectURL === "function" ? URL : null;
    this.thumbnails = new ThumbLoader({ fetch: deps.fetch, objectUrls });
  }

  /** The current view. */
  view(): ViewState {
    const view = JSON.parse(this.model.view()) as ViewState;
    this.latest = view;
    return view;
  }

  protected publish(event?: ModelEvent): void {
    // a slice of work that left the view as it was changed nothing to show
    if (event === "WorkTick" && this.model.workChangedView?.() === false) return;
    this.deps.onView(this.view());
  }

  protected refused(): void {
    // A model that refuses an event (stored state it cannot read, say) must not blank the page.
    this.deps.onNotice({ id: "ui-state-error", args: {} });
  }

  /**
   * Routes a key press: every key goes to the model, which decides what it
   * means (the History dropdown's highlight and Tab completion included).
   * `inQueryField` is false when the page's keyboard focus is outside the
   * Query field: the model then also types a printable key into the Query.
   * Returns whether the caller must stop the browser's own handling
   * (`preventDefault`): only for keys the model claims, so paste, select-all
   * and the like keep working in the Query field.
   */
  pressKey(e: KeyLike, inQueryField = true): boolean {
    const event = keyEvent(e, inQueryField);
    if (event === null) return false;
    let claimed = false;
    try {
      claimed = this.model.claims_key(JSON.stringify(event));
    } catch {
      claimed = false;
    }
    this.send(event);
    return claimed;
  }

  /** Opens the window: Opened, History, local and account Saved searches, the event stream. */
  start(options: { admin: boolean; guest?: boolean; username?: string | null; query?: string; restore?: string }): void {
    const server = serverKey(this.deps.base);
    this.send("Opened");
    this.send({ HistoryLoaded: this.deps.state.history() });
    this.send({ SavedSearchesLoaded: { store: "Local", ...this.deps.state.localSavedSearches() } });
    this.send({ RemapRulesChanged: { server, rules: this.deps.state.remapRules(server) } });
    this.admin = options.admin;
    this.send({ ServerAdminChanged: { server, admin: options.admin } });
    // the Guest has no account: its Saved searches are the browser's
    this.opened = { guest: options.guest === true, username: options.guest === true ? null : options.username };
    if (!this.opened.guest) void this.loadAccountSearches(server);
    this.stopWatching = this.deps.watchVisible?.(() => void this.checkSession()) ?? null;
    this.listen();
    if (options.restore) {
      // the window the address held: the Query is run without entering the History
      this.send({ WindowStateRestored: { state: options.restore } });
    } else if (options.query) {
      this.send({ QueryChanged: options.query });
      this.send("EnterPressed");
    }
    // The Sources that were searched locally come back as the Synced indexes load; until then they are searched on the Server.
    void this.local?.restoreKept(this.deps.databases).catch(() => {});
  }

  close(): void {
    this.closed = true;
    this.thumbnails.close();
    this.local?.close();
    for (const c of this.searches.values()) c.abort();
    this.searches.clear();
    for (const t of this.timers) this.deps.clearTimeout(t);
    this.timers.clear();
    this.source?.close();
    this.source = null;
    this.stopWatching?.();
    this.stopWatching = null;
  }

  /** The Server's description of what to show for a Hit in the Preview pane. */
  async loadPreview(row: Row, signal: AbortSignal): Promise<PreviewDescriptor> {
    const path = databasePath(row.source, "preview", row.hit.path);
    try {
      const response = await this.deps.fetch(apiUrl(this.deps.base, path), { credentials: "same-origin", signal });
      if (response.status === 401) {
        this.signedOut();
        return { kind: "none", reason: "401" };
      }
      if (response.ok) return (await response.json()) as PreviewDescriptor;
      if (response.status === 429) return { kind: "none", reason: "rate_limited", retry_after: retryAfterSeconds(response) ?? 1 };
      // an error body says why (`no_content_permission`, `file_missing`); a bare status is the fallback
      const body = (await response.json().catch(() => null)) as { code?: string } | null;
      // the model locks the Hit's Preview and says why (a signed-in User is told to ask the Admin, the Guest to sign in)
      if (body?.code === "no_content_permission" && !signal.aborted) this.send({ ContentRefused: hitKey(row) });
      return { kind: "none", reason: body?.code ?? String(response.status) };
    } catch {
      return { kind: "none", reason: "unreachable" };
    }
  }

  /** The absolute URL of a path the Server gave below the base (a preview's `content_url`). */
  resolve(url: string): string {
    return new URL(url, this.deps.base).toString();
  }

  private signedOut(): void {
    if (this.closed) return;
    this.close();
    this.deps.onSignedOut();
  }

  /**
   * Reads the account's Saved searches. At start a failed read leaves the list empty; a re-read (`again`) keeps the list it
   * has. Only the newest read counts: an answer older than one already applied is dropped.
   */
  private async loadAccountSearches(server: string, again = false): Promise<void> {
    const store = { Account: { server } };
    const read = ++this.savedReads;
    try {
      const response = await this.deps.fetch(apiUrl(this.deps.base, "api/v1/saved-searches"), { credentials: "same-origin" });
      if (response.status === 401) return this.signedOut();
      if (!response.ok) throw new Error(String(response.status));
      const list = (await response.json()) as unknown[];
      if (read <= this.savedApplied || this.closed) return;
      this.savedApplied = read;
      // an account entry always has the Server's numeric id
      const searches = list
        .filter((s): s is SavedSearch => isSavedSearch(s) && typeof (s as { id?: unknown }).id === "number")
        .map((s) => ({ ...s, store }));
      this.send({ SavedSearchesLoaded: { store, searches, skipped: list.length - searches.length } });
    } catch {
      if (!again && read > this.savedApplied && !this.closed) {
        this.savedApplied = read;
        this.send({ SavedSearchesLoaded: { store, searches: [], skipped: 0 } });
      }
    }
  }

  private listen(): void {
    if (!this.deps.eventSource || this.closed) return;
    this.source?.close();
    const source = this.deps.eventSource(apiUrl(this.deps.base, "api/v1/events"));
    this.source = source;
    for (const name of SERVER_EVENT_NAMES) {
      source.addEventListener(name, (message) => {
        let data: unknown = null;
        try {
          data = JSON.parse(message.data);
        } catch {
          return;
        }
        if (name === "resync") {
          // Events were lost and cannot be replayed: start over from the Server's state.
          this.deps.onResync?.(this.latest?.query ?? "");
          return;
        }
        const now = this.deps.now();
        this.oneEnd(() => {
          const part = configChangedPart(name, data);
          if (part === "databases") void this.refreshDatabaseList(true);
          // the Users changed: the Admin flag may be among it; who the Server sees now says
          if (part === "users") void this.checkSession();
          // the model decides whether the account's Saved searches are read again (the Guest has none)
          if (part === "saved_searches") this.send({ ServerSavedSearchesChanged: { server: serverKey(this.deps.base) } });
          this.deps.onServerEvent?.(name, data, now);
          const event = modelEventFor(name, data, now);
          if (event) this.send(event);
        });
      });
    }
    source.addEventListener("open", () => {
      // a stream that opens again after a break: the session may have changed meanwhile
      if (++this.opens > 1) {
        void this.checkSession();
        this.deps.onEventsReopened?.();
      }
      this.eventAttempts = 0;
      if (this.eventsFailedShown) {
        this.eventsFailedShown = false;
        this.deps.onNoticeEnd?.("ui-events-failed");
      }
    });
    // A refused stream (`too_many_streams`, a proxy that cuts it) closes the
    // source for good: say so once, and try again with growing pauses. A
    // dropped one reconnects by itself.
    source.addEventListener("error", () => {
      if (source.readyState !== EVENT_SOURCE_CLOSED || this.closed) return;
      const expired = this.deps.accessExpired;
      if (expired) {
        void expired().then((ended) => {
          if (this.closed) return;
          if (!ended) return this.eventsFailed();
          this.close();
          this.deps.onAccessExpired?.();
        });
        return;
      }
      this.eventsFailed();
    });
  }

  private eventsFailed(): void {
    if (!this.eventsFailedShown) {
      this.eventsFailedShown = true;
      this.deps.onNotice({ id: "ui-events-failed", args: {} });
    }
    this.retryEvents();
  }

  /** Opens the event stream again after a pause that doubles up to a cap; a 401 on the way means the session is over. */
  private retryEvents(): void {
    const delay = Math.min(EVENT_RETRY_FIRST_MS * 2 ** this.eventAttempts, EVENT_RETRY_CAP_MS);
    this.eventAttempts++;
    const handle = this.deps.setTimeout(() => {
      this.timers.delete(handle);
      void this.checkSessionThenListen();
    }, delay);
    this.timers.add(handle);
  }

  private async checkSessionThenListen(): Promise<void> {
    if (await this.checkSession()) this.listen();
  }

  /**
   * Asks who the Server sees now and compares it with who the window was opened for. Returns whether the window goes on:
   * false when it was closed, the session ended (401) or is someone else's (a Server with guest access answers a missing
   * cookie as the Guest). For the same principal it also re-reads the Databases list for the `content` Permission. Unreachable or unreadable keeps the window: the stream fails again and backs off.
   */
  private async checkSession(): Promise<boolean> {
    if (this.closed) return false;
    if (this.signingOut) return true;
    let who: WhoAmI | null;
    try {
      const response = await this.deps.fetch(apiUrl(this.deps.base, "api/v1/user"), { credentials: "same-origin" });
      if (this.closed) return false;
      if (response.status === 401) {
        this.signedOut();
        return false;
      }
      who = response.ok ? ((await response.json()) as WhoAmI | null) : null;
    } catch {
      return !this.closed;
    }
    if (this.closed) return false;
    if (who === null || typeof who !== "object") return true;
    const guest = who.guest === true;
    const username = guest ? null : (who.username ?? null);
    const same = guest === this.opened.guest && (this.opened.username === undefined || username === this.opened.username);
    if (same && !this.signingOut) {
      void this.refreshDatabaseList();
      if (!guest && typeof who.is_admin === "boolean") this.adminNow(who.is_admin);
    }
    if (same || this.signingOut) return true; // the sign-out may have begun while the answer was under way
    this.close();
    (this.deps.onSessionChanged ?? this.deps.onSignedOut)();
    return false;
  }

  /** The Server says whether the User is its Admin: both models and the page follow a change. */
  private adminNow(admin: boolean): void {
    if (admin === this.admin || this.closed) return;
    this.admin = admin;
    this.send({ ServerAdminChanged: { server: serverKey(this.deps.base), admin } });
    this.deps.onAdminChanged?.(admin);
  }

  /**
   * Re-reads the Databases list: tells the model the whole list when `announce` (the Server said the Databases changed), and
   * the `content` Permission when it differs, over the window's own Sources.
   * Overlapping checks share one read; a check that arrives during it brings exactly one more read after it, so the last
   * answer is the latest. A failed read or a late answer changes nothing.
   */
  private async refreshDatabaseList(announce = false): Promise<void> {
    if (this.refreshing) {
      this.refreshAgain = true;
      this.announceAgain ||= announce;
      return;
    }
    this.refreshing = true;
    try {
      do {
        this.refreshAgain = false;
        const say = announce || this.announceAgain;
        announce = false;
        this.announceAgain = false;
        await this.readDatabaseList(say);
      } while (this.refreshAgain && !this.closed);
    } finally {
      this.refreshing = false;
    }
  }

  private async readDatabaseList(announce = false): Promise<void> {
    try {
      const response = await this.deps.fetch(apiUrl(this.deps.base, "api/v1/databases"), { credentials: "same-origin" });
      if (!response.ok) return;
      const list = (await response.json()) as { name?: string; content?: boolean }[];
      if (this.closed || !Array.isArray(list)) return;
      const named = list.filter((d): d is { name: string; content?: boolean } => typeof d.name === "string");
      if (announce) {
        // the model takes the whole list: from now on these are the window's Sources
        this.databases = named.map((d) => d.name);
        const databases = named.map((d) => ({ id: d.name, display_name: d.name }));
        this.send({
          ServerDatabasesChanged: { server: serverKey(this.deps.base), guest: this.opened.guest, databases },
        });
      }
      const own = this.databases;
      const held = contentPermissionOf(own ? named.filter((d) => own.includes(d.name)) : named);
      if (held === this.contentPermission) return;
      this.contentPermission = held;
      this.send({ ContentPermissionChanged: held });
    } catch {
      // keeps the value it has
    }
  }

  private after(ms: number, event: ModelEvent): void {
    const handle = this.deps.setTimeout(() => {
      this.timers.delete(handle);
      this.send(event);
    }, ms);
    this.timers.add(handle);
  }

  protected execute(command: ModelCommand): void {
    // the model works through many rows a slice at a time, after the input waiting
    if ("ScheduleWork" in command) return this.after(0, "WorkTick");
    if ("ScheduleDebounce" in command) {
      return this.after(command.ScheduleDebounce.delay_ms, { DebounceElapsed: { generation: command.ScheduleDebounce.generation } });
    }
    if ("ScheduleServerPause" in command) {
      return this.after(command.ScheduleServerPause.delay_ms, { ServerPauseElapsed: { generation: command.ScheduleServerPause.generation } });
    }
    if ("ScheduleHistoryPause" in command) {
      return this.after(command.ScheduleHistoryPause.delay_ms, { HistoryPauseElapsed: { generation: command.ScheduleHistoryPause.generation } });
    }
    if ("StartServerSearch" in command) return this.startSearch(command.StartServerSearch);
    if ("CancelServerSearch" in command) {
      return this.searches.get(`${command.CancelServerSearch.generation}:${command.CancelServerSearch.source}`)?.abort();
    }
    if ("LoadViewSettings" in command) {
      const database = command.LoadViewSettings.database;
      return this.send({ ViewSettingsLoaded: { database, settings: this.deps.state.viewSettings(database) } });
    }
    if ("PersistViewSettings" in command) {
      return this.deps.state.saveViewSettings(command.PersistViewSettings.database, command.PersistViewSettings.settings);
    }
    // History is kept whole: what StoreHistory says (the native host does the same; AppendHistory is ignored by both).
    if ("StoreHistory" in command) return this.deps.state.saveHistory(command.StoreHistory.entries);
    if ("LoadAccountSavedSearches" in command) return void this.loadAccountSearches(command.LoadAccountSavedSearches.server, true);
    if ("SaveSearch" in command) return void this.saveSearch(command.SaveSearch.search);
    if ("CopyToClipboard" in command) return this.copy(command.CopyToClipboard.text);
    if ("CopyLink" in command) {
      const origin = this.deps.publicUrl?.() || serverKey(this.deps.base);
      const links = command.CopyLink.targets.map((t) => hitLink(origin, t.source, t.published_path));
      return this.copy(links.join("\n"));
    }
    if ("OpenUrl" in command) return this.openUrl(command.OpenUrl.url);
    if ("AddWebLink" in command) return this.deps.onAddWebLink?.(command.AddWebLink.server, command.AddWebLink.published_path);
    if ("Download" in command) {
      for (const t of command.Download.targets) this.download(t);
      return;
    }
    if ("StartUpdate" in command) return void this.requestUpdate("POST", command.StartUpdate.source);
    if ("StopUpdate" in command) return void this.requestUpdate("DELETE", command.StopUpdate.source);
    if ("NotifyUpdate" in command) {
      const { outcome, source, server } = command.NotifyUpdate;
      if (this.deps.updateEnds && !this.deps.updateEnds.first(server, source, outcome)) return;
      return this.deps.onNotice({ id: `update-notify-${outcome.toLowerCase()}`, args: { database: source } });
    }
    if ("SetLanguage" in command) {
      // Settings owns the stored language: a pick is its `LanguageChosen`, the page's callback sends it.
      return this.deps.onLanguage(command.SetLanguage.language);
    }
    if ("UserMenuAction" in command) {
      const item = command.UserMenuAction.item;
      if (item === "SignOut") return void this.signOut();
      // the Saved searches link lives in the Account category
      if (item === "AccountSavedSearches" && this.deps.onOpenSettings) return this.deps.onOpenSettings("Account");
      return this.deps.onNotice({ id: "user-menu-unavailable", args: {} });
    }
    if ("OpenSettings" in command) {
      // The Guest's own "Sign in" goes straight to the sign-in page; every other request opens the dialog.
      const category = command.OpenSettings.category;
      if (category === "SignIn" && this.deps.onSignIn) return this.deps.onSignIn();
      if (this.deps.onOpenSettings) return this.deps.onOpenSettings(category);
      return this.deps.onNotice({ id: "user-menu-unavailable", args: {} });
    }
    if ("SignInForHitLink" in command) {
      if (this.deps.onSignInForHitLink) this.deps.onSignInForHitLink();
      return;
    }
    if ("OpenAddFolder" in command) {
      if (this.deps.onOpenAddFolder) return this.deps.onOpenAddFolder(command.OpenAddFolder.server);
      return this.deps.onNotice({ id: "user-menu-unavailable", args: {} });
    }
    // Sync and local search go to the Worker. File
    // actions and path checks are native: the model does not emit them for this platform.
    this.local?.handle(command);
  }

  /** The clipboard dependency says by itself (a toast) whether the copy worked. */
  private copy(text: string): void {
    void this.deps.clipboard.copy(text);
  }

  /** A Web link opens in a new window the page cannot reach back into; the Server vouches for http(s) addresses only. */
  private openUrl(url: string): void {
    if (!/^https?:\/\//i.test(url)) return;
    window.open(url, "_blank", "noopener");
  }

  private download(t: ActionTarget): void {
    const path = databasePath(t.source, "content", t.published_path, "&download=1");
    this.deps.download(apiUrl(this.deps.base, path), t.published_path.split("/").pop() || t.source);
  }

  private startSearch(body: Extract<ModelCommand, { StartServerSearch: unknown }>["StartServerSearch"]): void {
    const key = `${body.generation}:${body.source}`;
    const controller = new AbortController();
    this.searches.set(key, controller);
    void runServerSearch({
      fetch: this.deps.fetch,
      base: this.deps.base,
      generation: body.generation,
      source: body.source,
      query: body.query,
      order: body.order,
      timeZone: body.time_zone ?? this.timeZoneFallback,
      signal: controller.signal,
      emit: (event) => this.send(event),
      // a 401 ends the session for the Guest too (guest access turned off): the sign-in page
      onUnauthorized: () => this.signedOut(),
    }).finally(() => this.searches.delete(key));
  }

  private async saveSearch(search: SavedSearch): Promise<void> {
    const key = savedKey(search);
    if (search.store === "Local") {
      this.deps.state.saveLocalSearch(search);
      return this.send({ SaveSearchStored: { key, id: null } });
    }
    try {
      const path = search.id === null ? "api/v1/saved-searches" : `api/v1/saved-searches/${search.id}`;
      const response = await this.deps.fetch(apiUrl(this.deps.base, path), {
        method: search.id === null ? "POST" : "PUT",
        headers: JSON_WRITE_HEADERS,
        body: JSON.stringify({ name: search.name, query: search.query, view_settings: search.view_settings }),
        credentials: "same-origin",
      });
      if (response.status === 401) return this.signedOut();
      if (!response.ok) throw new Error(String(response.status));
      const saved = (await response.json()) as { id?: number };
      this.send({ SaveSearchStored: { key, id: saved.id ?? search.id } });
    } catch {
      this.send({ SaveSearchFailed: { key } });
    }
  }

  /** Runs the work that hands one event to the models, so that an Update end both ask a notice for is told once. */
  private oneEnd(work: () => void): void {
    if (this.deps.updateEnds) this.deps.updateEnds.during(work);
    else work();
  }

  /**
   * Starts (POST) or stops (DELETE) the Update of a Database; progress and the
   * outcome arrive as Server events. As the GUI does, a start the Server refuses
   * or cannot be asked is an Update that failed (the model tells the User); a
   * Stop that fails is not told.
   */
  private async requestUpdate(method: "POST" | "DELETE", database: string): Promise<void> {
    let failed = false;
    try {
      const response = await this.deps.fetch(apiUrl(this.deps.base, `api/v1/admin/databases/${encodeURIComponent(database)}/update`), {
        method,
        headers: WRITE_HEADERS,
        credentials: "same-origin",
      });
      if (response.status === 401) return this.signedOut();
      failed = !response.ok;
    } catch {
      failed = true;
    }
    if (failed && method === "POST" && !this.closed) {
      const now = this.deps.now();
      this.oneEnd(() => this.send({ UpdateFinished: { source: database, outcome: "Failed", now } }));
    }
  }

  private async signOut(): Promise<void> {
    this.deps.beforeSignOut?.();
    this.signingOut = true; // the sign-out always ends in `signedOut()`, so the flag never needs to go back
    if (this.deps.signIn === "cloudflare_access") return this.signOutOfAccess();
    let logoutUrl: string | null = null;
    try {
      const response = await this.deps.fetch(apiUrl(this.deps.base, "api/v1/session"), {
        method: "DELETE",
        headers: WRITE_HEADERS,
        credentials: "same-origin",
      });
      // a session from an OIDC sign-in also ends at the provider: the answer carries where to go for that
      if (response.status === 200) logoutUrl = providerLogoutUrl(await response.json());
    } catch {
      // the session may still be open on the Server; this page is done with it
    }
    // What this User stored in this browser goes with the session. Bounded: a stuck deletion must not keep them signed in.
    // Only an explicit sign-out deletes: a session that expired keeps its data, which stays under the User's own key.
    if (logoutUrl !== null) return this.leaveAfterWipe(logoutUrl);
    const local = this.local;
    try {
      await local?.wipe();
    } catch {
      this.deps.onNotice({ id: "local-data-not-deleted", args: {} });
    } finally {
      await this.signedOutOrNamed();
    }
  }

  /** Cloudflare Access signed this User in: there is no session to end. The browser's data goes, then Cloudflare's own logout. */
  private signOutOfAccess(): Promise<void> {
    // the root of the host: the logout is Cloudflare's, not below the base path
    return this.leaveAfterWipe(new URL("/cdn-cgi/access/logout", this.deps.base).toString());
  }

  /** The browser's data goes, then the page leaves for `url` for good (the provider's logout). A wipe that fails is not silent: the User decides whether to go on. */
  private async leaveAfterWipe(url: string): Promise<void> {
    const leave = () => {
      this.close();
      this.deps.navigate(url);
    };
    try {
      await this.local?.wipe();
    } catch {
      this.deps.onNotice({ id: "local-data-not-deleted-access", args: {} }); // the id App.svelte attaches the Continue button to
      if (this.deps.onContinueSignOut) return this.deps.onContinueSignOut(leave);
    }
    leave();
  }

  /**
   * A session just ended. Behind Cloudflare Access the same browser is still signed in there: the page reads who the Server
   * sees now and comes back as that User. Anything else (nobody, the Guest, an error) is the sign-out it always was.
   */
  private async signedOutOrNamed(): Promise<void> {
    if (this.deps.signIn === "session" && this.deps.onSessionChanged) {
      try {
        const response = await this.deps.fetch(apiUrl(this.deps.base, "api/v1/user"), { credentials: "same-origin" });
        const named = response.ok ? signInKindOf(await response.json()) : null;
        if (named === "cloudflare_access" && !this.closed) {
          this.close();
          return this.deps.onSessionChanged();
        }
      } catch {
        // not named: the sign-out stands
      }
    }
    this.signedOut();
  }
}

/** The provider's logout address in the Server's sign-out answer; only an http(s) one is ever navigated to. */
function providerLogoutUrl(body: unknown): string | null {
  const url = (body as { logout_url?: unknown } | null)?.logout_url;
  if (typeof url !== "string") return null;
  try {
    return /^https?:$/.test(new URL(url).protocol) ? url : null;
  } catch {
    return null;
  }
}
