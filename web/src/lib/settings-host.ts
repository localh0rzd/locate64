import { apiUrl } from "./base";
import { WRITE_HEADERS } from "./http";
import { ModelRunner } from "./model-runner";
import type { LocalState } from "./storage";
import type {
  ListedToken,
  Message,
  Language,
  ModelEvent,
  RemapRuleText,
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
}

/**
 * Runs the settings model and does what it asks, as `Host` does for the
 * search window: browser storage for the preferences and Remap rules, the
 * User's own tokens over the Server API. It decides nothing.
 */
export class SettingsHost extends ModelRunner<SettingsCommand> {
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
  }

  protected refused(): void {
    this.deps.onNotice({ id: "ui-state-error", args: {} });
  }

  protected publish(): void {
    this.deps.onView(this.view());
  }

  protected execute(command: SettingsCommand): void {
    if (command === "LoadPreferences") return this.send({ PreferencesLoaded: this.deps.state.preferences() });
    if (command === "ListOwnTokens") return void this.listTokens();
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
    // ThemeChanged and ColorSchemeChanged: the page reads the scheme from the view.
    // Native-only commands and the Admin sections (pass B) are not executed here.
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
