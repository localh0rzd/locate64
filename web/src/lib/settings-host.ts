import { apiUrl } from "./base";
import type { AdminResponses } from "./admin-responses";
import { SavedTracker } from "./save-marks.svelte";
import { browseFolder, callOf, fetchRemapSuggestions, previewsOf, runAdminAction } from "./admin-api";
import { WRITE_HEADERS } from "./http";
import { loadWebLinks, storeWebLinks } from "./web-links-api";
import type { UpdateEnds } from "./update-ends";
import { ModelRunner } from "./model-runner";
import type { LocalState } from "./storage";
import type {
  AdminAction,
  ListedToken,
  Message,
  Language,
  ModelEvent,
  RemapRuleText,
  WebLinkScope,
  WebLinkText,
  SettingsCommand,
  SettingsModel,
  SettingsViewState,
  StoredPreferences,
} from "./types";

export interface SettingsHostDeps {
  fetch: typeof fetch;
  /** The base URL (`document.baseURI`); every API call is relative to it. */
  base: string;
  state: LocalState;
  onView(view: SettingsViewState): void;
  /** The preferences were stored (the page tells the search window the History limit). */
  onPreferences?(preferences: StoredPreferences): void;
  /** The Server's Remap rules were stored (the page tells the search window). */
  onRemapRules?(server: string, rules: RemapRuleText[]): void;
  /** A message for the User the page has no place for (the model refused an event). */
  onNotice(message: Message): void;
  /** History was cleared: the search window must not write its copy back. */
  onHistoryCleared?(): void;
  /** The language in use changed (picked in Settings, or followed from the browser). */
  onLanguage(language: Language): void;
  /** The Server answered 401: the session is over. */
  onSignedOut(): void;
  /** The Guest chose "Sign in to see more": show the sign-in page. */
  onSignIn?(): void;
  /** The model says the dialog is done: close it. */
  onClose(): void;
  /** The viewer is the Guest: a 401 is then no lost session. */
  guest?: boolean;
  /** Timers for the progress polling of a Server's running Updates (the browser's by default). */
  setTimeout?: (fn: () => void, ms: number) => unknown;
  clearTimeout?: (handle: unknown) => void;
  /** Told what the Server answered to each Admin call, for the page's forms. */
  responses?: AdminResponses;
  /** Milliseconds since the epoch, for the model's event clock. */
  clock?: () => number;
  /** Shared with the search window: an Update end both models ask a notice for is told once. */
  updateEnds?: UpdateEnds;
}

/** How often the Server is asked for the status of its running Updates. */
const PROGRESS_POLL_MS = 1000;

/**
 * Runs the settings model and does what it asks, as `Host` does for the
 * search window: browser storage for the preferences and Remap rules, the
 * User's own tokens over the Server API. It decides nothing.
 */
export class SettingsHost extends ModelRunner<SettingsCommand> {
  /** The "✓ Saved" marks still to be shown: it outlives the dialog, as the model does. */
  readonly marks = new SavedTracker();

  constructor(
    protected model: SettingsModel,
    private deps: SettingsHostDeps,
  ) {
    super(model);
  }

  view(): SettingsViewState {
    return JSON.parse(this.model.view()) as SettingsViewState;
  }

  /** Executes what the model asked for when it was made, and publishes the first view. */
  start(): void {
    this.within(() => {
      for (const command of JSON.parse(this.model.drain_commands()) as SettingsCommand[]) this.execute(command);
    });
  }

  close(): void {
    this.closed = true;
    this.marks.close();
    if (this.pollTimer !== null) (this.deps.clearTimeout ?? ((h) => clearTimeout(h as number)))(this.pollTimer);
    this.pollTimer = null;
  }

  /** Servers whose Admin sections were asked for their Users and Databases (once each, as the desktop does). */
  private opened = new Set<string>();
  /** Status calls not answered yet, per server. */
  private statusInFlight = new Map<string, number>();
  private pollTimer: unknown = null;

  protected refused(): void {
    this.deps.onNotice({ id: "ui-state-error", args: {} });
  }

  protected publish(): void {
    const view = this.view();
    this.marks.observe(view.marks);
    const servers = view.admin?.servers.map((s) => s.server) ?? [];
    for (const server of [...this.opened]) if (!servers.includes(server)) this.opened.delete(server);
    const fresh = servers.filter((server) => !this.opened.has(server));
    for (const server of fresh) this.opened.add(server);
    if (fresh.length > 0) {
      // each event publishes the view that follows it
      for (const server of fresh) {
        this.send({ AdminUsersRequested: { server } });
        this.send({ ServerDatabasesRequested: { server } });
        this.send({ AdminGuestAccessRequested: { server } });
        this.send({ AdminPublicUrlRequested: { server } });
      }
      return;
    }
    this.deps.onView(view);
    this.schedulePoll(view);
  }

  /** While a Server's Database updates, the Server is asked for the status on a timer. */
  private schedulePoll(view: SettingsViewState): void {
    if (this.pollTimer !== null || this.closed) return;
    if (this.runningServers(view).length === 0) return;
    this.pollTimer = (this.deps.setTimeout ?? ((fn, ms) => setTimeout(fn, ms)))(() => {
      this.pollTimer = null;
      const now = (this.deps.clock ?? Date.now)();
      const wire = { secs_since_epoch: Math.floor(now / 1000), nanos_since_epoch: (now % 1000) * 1_000_000 };
      const due = this.runningServers(this.view()).filter((server) => !this.statusInFlight.get(server));
      if (due.length === 0) return this.schedulePoll(this.view());
      for (const server of due) this.send({ ServerUpdateProgressRequested: { server, now: wire } });
    }, PROGRESS_POLL_MS);
  }

  private runningServers(view: SettingsViewState): string[] {
    return (view.admin?.servers ?? []).filter((s) => s.databases.databases.some((d) => d.update.line !== null)).map((s) => s.server);
  }

  protected execute(command: SettingsCommand): void {
    if (command === "LoadPreferences") return this.send({ PreferencesLoaded: this.deps.state.preferences() });
    if (command === "ListOwnTokens") return void this.listTokens();
    if (command === "LoadOwnEffectiveRules") return void this.loadOwnRules();
    if (command === "OpenSignIn") return this.deps.onSignIn?.();
    if (command === "CloseWindow") return this.deps.onClose();
    if (command === "ClearHistory") {
      this.deps.state.clearHistory();
      return this.deps.onHistoryCleared?.();
    }
    if (typeof command === "string") return;
    if ("StorePreferences" in command) {
      this.deps.state.savePreferences(command.StorePreferences);
      return this.deps.onPreferences?.(command.StorePreferences);
    }
    if ("LoadRemapRules" in command) {
      const server = command.LoadRemapRules.server;
      return this.send({ RemapRulesLoaded: { server, rules: this.deps.state.remapRules(server) } });
    }
    if ("StoreRemapRules" in command) {
      const { server, rules } = command.StoreRemapRules;
      this.deps.state.saveRemapRules(server, rules);
      return this.deps.onRemapRules?.(server, rules);
    }
    if ("RevokeOwnToken" in command) return void this.revokeToken(command.RevokeOwnToken.id);
    if ("LanguageChanged" in command) return this.deps.onLanguage(command.LanguageChanged.language);
    if ("NotifyUpdate" in command) {
      const { outcome, database, server } = command.NotifyUpdate;
      if (this.deps.updateEnds && !this.deps.updateEnds.first(server, database, outcome)) return;
      return this.deps.onNotice({ id: `update-notify-${outcome.toLowerCase()}`, args: { database } });
    }
    // the page of Server administration the User had open is gone: say why
    if ("NotifyAdminLost" in command) return this.deps.onNotice({ id: "admin-lost", args: {} });
    if ("FetchRemapSuggestions" in command) return void this.suggestions(command.FetchRemapSuggestions.server);
    if ("AdminRequest" in command) return void this.admin(command.AdminRequest.server, command.AdminRequest.action);
    if ("BrowseFolder" in command) return void this.browse(command.BrowseFolder.path);
    if ("LoadWebLinks" in command) return void this.loadLinks(command.LoadWebLinks.server);
    if ("StoreAdminWebLinks" in command) return void this.storeLinks(command.StoreAdminWebLinks.server, "Admin", command.StoreAdminWebLinks.links);
    if ("StoreOwnWebLinks" in command) return void this.storeLinks(command.StoreOwnWebLinks.server, "Own", command.StoreOwnWebLinks.links);
    // ThemeChanged and ColorSchemeChanged: the page reads the scheme from the view.
    // Native-only commands are not executed here.
  }

  private async loadLinks(server: string): Promise<void> {
    const result = await loadWebLinks({ fetch: this.deps.fetch, base: this.deps.base });
    if ("Err" in result) {
      if (result.Err === "NotSignedIn") return this.signedOut();
      return this.send({ WebLinksLoadFailed: { server } });
    }
    this.send({ WebLinksLoaded: { server, ...result.Ok } });
  }

  private async storeLinks(server: string, scope: WebLinkScope, links: WebLinkText[]): Promise<void> {
    const result = await storeWebLinks({ fetch: this.deps.fetch, base: this.deps.base }, scope, links);
    if (result === "NotSignedIn") return this.signedOut();
    this.send({ WebLinksStored: { server, scope, result } });
  }

  private async browse(path: string): Promise<void> {
    const result = await browseFolder({ fetch: this.deps.fetch, base: this.deps.base }, path);
    if ("Err" in result && result.Err === "NotSignedIn") return this.signedOut();
    // the model matches the answer to the folder it asked for
    this.send({ FolderWizardBrowsed: { path, result } });
  }

  private async suggestions(server: string): Promise<void> {
    const result = await fetchRemapSuggestions({ fetch: this.deps.fetch, base: this.deps.base });
    if ("Err" in result && result.Err === "NotSignedIn") return this.signedOut();
    this.send({ RemapSuggestionsReported: { server, result } });
  }

  private async admin(server: string, action: AdminAction): Promise<void> {
    const status = typeof action === "object" && "Databases" in action && action.Databases === "Status";
    if (status) this.statusInFlight.set(server, (this.statusInFlight.get(server) ?? 0) + 1);
    const result = await runAdminAction({ fetch: this.deps.fetch, base: this.deps.base }, action);
    if (status) {
      const left = (this.statusInFlight.get(server) ?? 1) - 1;
      if (left > 0) this.statusInFlight.set(server, left);
      else this.statusInFlight.delete(server);
    }
    if ("Err" in result && result.Err === "NotSignedIn") return this.signedOut();
    const call = callOf(action);
    this.deps.responses?.emit({ server, call, result });
    this.send({ AdminResponded: { server, call, result } });
  }

  private signedOut(): void {
    if (this.closed) return;
    this.closed = true;
    this.deps.onSignedOut();
  }

  private async listTokens(): Promise<void> {
    try {
      const response = await this.deps.fetch(apiUrl(this.deps.base, "api/v1/tokens"), { credentials: "same-origin" });
      if (response.status === 401) return this.signedOut();
      if (!response.ok) throw new Error(String(response.status));
      this.send({ OwnTokensListed: (await response.json()) as ListedToken[] });
    } catch {
      this.send("OwnTokensListFailed");
    }
  }

  private async loadOwnRules(): Promise<void> {
    try {
      const response = await this.deps.fetch(apiUrl(this.deps.base, "api/v1/user/effective-rules"), { credentials: "same-origin" });
      // a Guest has no session to lose: only a User's 401 ends the window
      if (response.status === 401 && !this.deps.guest) return this.signedOut();
      if (!response.ok) throw new Error(String(response.status));
      this.send({ OwnRulesLoaded: previewsOf(await response.json()) });
    } catch {
      this.send("OwnRulesLoadFailed");
    }
  }

  private async revokeToken(id: number): Promise<void> {
    try {
      const response = await this.deps.fetch(apiUrl(this.deps.base, `api/v1/tokens/${id}`), {
        method: "DELETE",
        headers: WRITE_HEADERS,
        credentials: "same-origin",
      });
      if (response.status === 401) return this.signedOut();
      if (!response.ok) throw new Error(String(response.status));
      this.send({ OwnTokenRevoked: { id } });
    } catch {
      this.send({ OwnTokenRevokeFailed: { id } });
    }
  }
}
