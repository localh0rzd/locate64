// The model's JSON shapes (see web/README.md and crates/locate64-wasm). The
// model decides everything; these types only describe what it sends.

export type Language = "en" | "de";

export interface Message {
  id: string;
  args: Record<string, number | string | string[]>;
}

export type SortKey = "name" | "path" | "size" | "modified" | "created";
export type Order = "ranked" | { key: SortKey; direction: "asc" | "desc" };
export type ViewMode = "details" | "list" | "thumbnails";
export type Column = "name" | "path" | "size" | "modified" | "created" | "ext" | "type" | "flags";

export interface ViewSettings {
  view: ViewMode;
  optional_columns: Column[];
  sort: Order;
  preview_open: boolean;
  preview_width: number;
  thumbnail_size: number;
}

export type SavedSearchStore = "Local" | { Account: { server: string } };

export interface SavedSearch {
  name: string;
  store: SavedSearchStore;
  query: string;
  view_settings: ViewSettings;
  id: number | null;
}

export interface SavedSearchKey {
  store: SavedSearchStore;
  name: string;
  id: number | null;
}

export interface Hit {
  database: string | null;
  path: string;
  name: string;
  type: "file" | "dir" | "link";
  flags: { hidden: boolean; system: boolean; readonly: boolean; symlink: boolean };
  size: number | null;
  folder_size: number | null;
  entry_count: number | null;
  mtime: number;
  btime: number | null;
  name_match_ranges: [number, number][];
  path_match_ranges: [number, number][];
  matched_via_folded_name: boolean;
  folded_name: string | null;
  rank_class: "exact" | "prefix" | "substring";
  /** The address the Server worked out for this Hit (a Web link); absent without one. */
  web_link?: string | null;
}

/** What a Hit's cells show, worked out by the model's wasm boundary (as native shows them). */
export interface RowDisplay {
  size: string;
  ext: string;
  type: string;
  flags: string;
}

export interface Row {
  display: RowDisplay;
  source: string;
  hit: Hit;
  path: string;
  source_kind: "Local" | "Server";
  remapped: boolean;
  path_ranges: [number, number][];
  source_name: string;
  /** The Hit has a Web link (the globe, Open in browser, Copy web link). */
  has_web_link: boolean;
  /** The Hit has a Web folder link (Open web folder in browser, Copy web folder link). */
  has_web_folder_link: boolean;
  /** The viewer may see the Hit's content (Preview, Download); false locks its Preview. */
  content_allowed: boolean;
  selected: boolean;
}

export interface UpdateRowView {
  line: Message | null;
  can_start: boolean;
  can_stop: boolean;
  stop_needs_confirmation: boolean;
}

export interface SearchLocallyView {
  enabled: boolean;
  /** Set while the user is asked to confirm the sync. */
  confirmation: { export_size: number | null; stored_bytes: number | null; lookup_failed: boolean; metered: boolean } | null;
  syncing: boolean;
  sync_available: boolean;
  sync_failed: boolean;
  /** The Synced index kept from the last session is loading: the toggle cannot be used meanwhile. */
  restoring: boolean;
  /** The Database's Export size as the host last said it (the confirmation's lookup or the Settings list); kept when the toggle goes off, null until known. */
  export_size?: number | null;
  /** Bytes the browser stores of its Synced index, as the Settings list last learned it. */
  stored_bytes?: number | null;
}

/** The browser's storage for the Settings list (null: it cannot say). */
export interface StorageEstimateView {
  usage: number | null;
  quota: number | null;
}

export interface SourceRow {
  source: string;
  kind: "Local" | "Server";
  checked: boolean;
  health: "Reachable" | "Unreachable";
  last_synced: Message | null;
  server: string | null;
  display_name: string;
  update: UpdateRowView;
  sync_progress: number | null;
  /** Native only, always null on the web: "syncing N%" or "sync failed". */
  sync_line: Message | null;
  /** Native only: the row offers "Sync now". Always false on the web. */
  can_sync_now: boolean;
  /** The web's "search locally" toggle of a Server Database; null when the Platform or the viewer has none (native, Guest, local Database). */
  search_locally: SearchLocallyView | null;
  /** The browser's storage for this Database's Synced index has a problem (refused persistence, evicted, unavailable). */
  storage_warning?: Message | null;
}

export interface ChipView {
  chip: string;
  state: "Unset" | "Custom" | { Set: string };
}

export interface ActionItem {
  action: string;
  enabled: boolean;
  disabled_reason: Message | null;
}

export interface StartPanel {
  history: string[];
  saved_searches: SavedSearch[];
  cheat_sheet: { syntax: string; message: Message }[];
  sources: SourceRow[];
}

/** Who the window is shown to (`Viewer`). */
export type Viewer = "user" | "guest";

export interface Header {
  server_name: string | null;
  /** The viewer is the Guest: the header says "Guest". */
  guest: boolean;
  /** The signed-in User's name (`admin (a)` for the Admin through the admin group); null for the Guest. */
  user: string | null;
  user_menu: string[];
  languages: { language: Language; selected: boolean }[];
}

export interface ViewState {
  query: string;
  mode: "StartPanel" | "Results";
  /** The rows around the scroll position: `rows[0]` is row `rows_start` of `row_count`. */
  rows: Row[];
  rows_start: number;
  row_count: number;
  sort: Order;
  columns: Column[];
  show_source_column: boolean;
  status: Message | null;
  cursor: number;
  chips: ChipView[];
  filter_menu: string[];
  chip_notice: Message | null;
  sidebar: {
    collapsed: boolean;
    rows: SourceRow[];
    can_update_all: boolean;
    groups: { server: string | null; rows: SourceRow[]; user_menu: string[]; unreachable: boolean }[];
    saved_searches: SavedSearch[];
  };
  suggestions: string[];
  history: string[] | null;
  history_requestable: boolean;
  /** A followed Hit link leads nowhere the viewer can see (`HitLinkGoneDismissed` takes the message down). */
  hit_link_gone: boolean;
  /** The Viewer is open on the focused Hit (`ViewerOpened` / `ViewerClosed`; the model closes it when the Hit goes away). */
  viewer_open: boolean;
  /** The Window state: the fragment (no `#`) of the Query, checked Sources, focused Hit, view settings and Viewer; `""` when untouched. */
  window_state: string;
  /** How deep the window is in the Navigation history: 0 on the Start panel, +1 with a Query, +1 with the Viewer open, +1 with a phone sheet open. */
  navigation_depth: number;
  warning: Message | null;
  /** A checked Source's last search was refused with 429 (`status-rate-limited`). */
  rate_limited: Message | null;
  /** A checked Source's last search was refused with 401 (the Guest's, or a token's). */
  sign_in_again: Message | null;
  /** A Source went away since the last Query (`status-source-gone`, args `count` and `name`: the display names joined by `', '`). */
  source_gone: Message | null;
  elapsed_ms: number | null;
  /** `elapsed_ms` as native's status bar words it. */
  elapsed_text: string | null;
  /** The size the Server's thumbnail endpoint is asked for (128, 256 or 512), in Thumbnails view. */
  thumbnail_bucket: number | null;
  /** A search is under way (the keystroke to the last answer); the page shows it after ~150 ms. */
  searching: boolean;
  complete: boolean;
  query_error: Message | null;
  notice: Message | null;
  selection: { count: number; total_size: number };
  selection_status: Message | null;
  streaming: { progress: Message } | null;
  scroll_top: number;
  searches_begun: number;
  new_above: number;
  actions: ActionItem[];
  context_menu: ActionItem[];
  context_menu_open: boolean;
  focus: "Query" | "Results" | "Panel";
  /** The row number of `focused_hit` among all the rows, when it is one of them. */
  focused_row: number | null;
  focused_hit: { source: string; published_path: string } | null;
  view_mode: ViewMode;
  preview_open: boolean;
  preview_width: number;
  preview_target: Row | null;
  /** Set while the Preview target is locked: why, and whether Sign in helps. */
  preview_lock: { reason: Message; sign_in: boolean } | null;
  thumbnail_size: number | null;
  saved_search_notice: Message | null;
  active_saved_search: SavedSearchKey | null;
  save_targets: SavedSearchStore[];
  can_save: boolean;
  start_panel: StartPanel | null;
  header: Header | null;
  /** The browser's storage, once reported for the open Settings list. */
  search_locally_storage?: StorageEstimateView | null;
  /** The phone layout is in force (`Platform.phone`). */
  phone: boolean;
  /** On a phone, the sheet that covers the results (at most one). */
  sheet: "Sources" | "Preview" | null;
  /** The view modes the switcher offers (no Details on a phone). */
  view_modes: ViewMode[];
  /** The History entry the arrow keys are on while the dropdown is open (the model keeps it). */
  history_highlight: number | null;
}

export interface ActionTarget {
  source: string;
  published_path: string;
  server: string | null;
  path: string;
}

// Events and commands are serde enums: a unit variant is a string, others
// are single-key objects. Hosts build and read them as such.
export type ModelEvent = string | Record<string, unknown>;

/** The commands the host executes (`SearchWindowCommand`); the model emits others only on platforms this app is not. */
export type ModelCommand =
  | { LoadAccountSavedSearches: { server: string } }
  | { ScheduleWork: Record<string, never> }
  | { ScheduleDebounce: { generation: number; delay_ms: number } }
  | { ScheduleServerPause: { generation: number; delay_ms: number } }
  | { ScheduleHistoryPause: { generation: number; delay_ms: number } }
  | { StartServerSearch: { generation: number; source: string; query: string; order: Order; time_zone: string | null } }
  | { CancelServerSearch: { generation: number; source: string } }
  | { LoadViewSettings: { database: string } }
  | { PersistViewSettings: { database: string; settings: ViewSettings } }
  | { AppendHistory: { query: string } }
  | { StoreHistory: { entries: string[] } }
  | { SaveSearch: { search: SavedSearch } }
  | { CopyToClipboard: { text: string } }
  | { CopyLink: { targets: ActionTarget[] } }
  | { OpenUrl: { url: string } }
  | { AddWebLink: { server: string; published_path: string } }
  | { Download: { targets: ActionTarget[] } }
  | { StartUpdate: { source: string } }
  | { StopUpdate: { source: string } }
  | { NotifyUpdate: { source: string; server: string | null; outcome: "Succeeded" | "Failed" | "Cancelled" } }
  | { SetLanguage: { language: Language } }
  | { UserMenuAction: { item: string; server: string | null } }
  | { OpenSettings: { category: SettingsCategory | null } }
  | { OpenAddFolder: { server: string } }
  | { SignInForHitLink: Record<string, never> }
  // Native-only or local-search commands: nothing to do here.
  | { Open: unknown }
  | { OpenFolder: unknown }
  | { OpenWith: unknown }
  | { CopyAsFile: unknown }
  | { DragOut: unknown }
  | { ShellMenu: unknown }
  | { CheckPathsExist: unknown }
  // Sync and local search: carried out by `LocalSearch` (the model emits them only for a Platform with `local_search`).
  | { LookUpExportSize: { source: string } }
  | { EstimateStorage: { sources: string[] } }
  | { PersistSearchLocally: { sources: string[] } }
  | { SyncSource: { source: string; trigger: "Manual" | "Automatic" } }
  | { SyncNow: { source: string } }
  | { CancelSync: { source: string } }
  | { DiscardSyncedIndex: { source: string } }
  | { RunLocalSearch: { generation: number; source: string; query: string; order: Order } };

export interface Model {
  dispatch(eventJson: string): string;
  view(): string;
  /** Whether the model acts on the key of this `KeyPressed` or `KeyPressedOutsideQueryField` event now. */
  claims_key(eventJson: string): boolean;
  /** Whether the last event's slice of work changed what the view shows (after a `WorkTick` that did not, the view is as it was). */
  workChangedView?(): boolean;
}

export interface PlatformJson {
  web: true;
  local_search: boolean;
  content_permission: boolean;
  metered_connection: boolean;
  phone: boolean;
  server_name: string | null;
  language: Language;
  time_zone: string | null;
  history_limit?: number;
  viewer?: Viewer;
  user?: string;
  oidc_account?: string;
}

// ---- The settings model (`SettingsWindowModel`, crates/locate64-wasm) ----

export type Theme = "System" | "Light" | "Dark";

/** What the web keeps in the browser's storage (`StoredPreferences`). */
export interface StoredPreferences {
  theme: Theme;
  language: Language | null;
  history_limit: number | null;
}

export interface RemapRuleText {
  from: string;
  to: string;
}

export interface ListedToken {
  id: number;
  name: string;
  /** Unix seconds. */
  created: number;
}

/** The groups the Settings dialog lists; which ones depend on the viewer (`SettingsCategory` in core). */
export type SettingsCategory = "General" | "IndexedFolders" | "WebLinks" | "Account" | "Server" | "WhatYouCanSearch" | "SignIn";

export type SettingsSection =
  | "SignIn"
  | "Databases"
  | "Servers"
  | "Schedule"
  | "Thumbnails"
  | "Protocol"
  | "Remap"
  | "Appearance"
  | "History"
  | "ApiTokens"
  | "OwnRules"
  | "SavedSearches"
  | "SearchLocally"
  | "WebLinks"
  | "ServerDatabases"
  | "Admin";

export interface RemapServerView {
  url: string;
  /** The add-a-rule row, kept by the model. */
  new_from: string;
  new_to: string;
  rules: { from: string; to: string; typed: RemapRuleText | null; target_warning: Message | null }[];
  error: Message | null;
  /** The rule a refused edit was of; `null` for an add. */
  error_row: number | null;
  /** The position the last move put a rule at. */
  moved_row: number | null;
  /** Counts the moves. */
  move_serial: number;
  test_path: string;
  test: { matched: number | null; result: string } | null;
  /** Suggested rules are being fetched from the Server. */
  import_fetching: boolean;
  import_error: Message | null;
  /** The suggestions awaiting the User's choice; `null` while the dialog is closed. */
  import: { from: string; to: string; selected: boolean; already_present: boolean }[] | null;
  import_enabled: boolean;
}

/** What to draw next to a field, check box, choice or row. */
export type SaveMark = { state: "saving" } | { state: "saved"; seq: number };

/** The part of the settings model's `ViewState` the non-Admin web sections read. */
export interface SettingsViewState {
  sections: SettingsSection[];
  categories: { category: SettingsCategory; server: string | null; label: Message; note: Message; sections: SettingsSection[] }[];
  category: SettingsCategory;
  category_server: string | null;
  window_state: string;
  footer: { button: "Close" | "Save"; saving: Message | null };
  /** "Save your changes before closing?", while it is asked. */
  close_question: { question: Message; pending: Message[] } | null;
  /** The "Saved" and "Saving" marks: `marks[["scan-path", root.id].join("\n")]`; the ids are listed
      at the core's `SavedKey`. Keep the highest `seq` seen in any view (also of marks whose control
      is not drawn) for the whole window and show a "Saved" only when its `seq` is above that; `seq`
      starts at 1 again with a new model. */
  marks: Record<string, SaveMark>;
  remap: { first_match_wins: Message; servers: RemapServerView[] };
  appearance: { theme: Theme; language: Language; language_from_os: boolean; color_scheme: "Light" | "Dark" };
  history: { limit: number; limit_text: string; limit_error: Message | null; limit_conflict: string | null; clear_pending: boolean };
  own_rules: { title: Message; rows: { database: string; path: string; permission: "Metadata" | "Content"; label: Message }[]; loading: boolean; error: Message | null; admin_note: Message; sign_in: boolean } | null;
  own_tokens: { tokens: ListedToken[]; loading: boolean; error: Message | null; revoking: number[] } | null;
  /** The Web links of each Server the viewer is in; `null` for the Guest. */
  web_links: { servers: WebLinksServerView[] } | null;
  /** Server administration; `null` unless the User is an Admin. */
  admin: AdminView | null;
  /** The add-folder wizard, while it is open. */
  folder_wizard: FolderWizardView | null;
}

/** The commands the web host executes for the non-Admin sections (`SettingsWindowCommand`). */
export type SettingsCommand =
  | "LoadPreferences"
  | "ListOwnTokens"
  | "LoadOwnEffectiveRules"
  | "OpenSignIn"
  | "ClearHistory"
  | "CloseWindow"
  | { StorePreferences: StoredPreferences }
  | { LoadRemapRules: { server: string } }
  | { StoreRemapRules: { server: string; rules: RemapRuleText[] } }
  | { RevokeOwnToken: { id: number } }
  | { ThemeChanged: { theme: Theme } }
  | { ColorSchemeChanged: { scheme: "Light" | "Dark" } }
  | { LanguageChanged: { language: Language } }
  | { FetchRemapSuggestions: { server: string } }
  | { LoadWebLinks: { server: string } }
  | { StoreAdminWebLinks: { server: string; links: WebLinkText[] } }
  | { StoreOwnWebLinks: { server: string; links: WebLinkText[] } }
  | { AdminRequest: { server: string; action: AdminAction } }
  | { BrowseFolder: { server: string; path: string } }
  | { NotifyUpdate: { server: string | null; database: string; outcome: "Succeeded" | "Failed" | "Cancelled" } }
  | { NotifyAdminLost: { server: string } };
// The model emits others too (native-only ones); the host leaves those alone.

export interface SettingsModel {
  dispatch(eventJson: string): string;
  drain_commands(): string;
  view(): string;
}

export interface SettingsPlatformJson {
  web: true;
  local_search: boolean;
  remap_servers: string[];
  os_language: string | null;
  admin_servers: string[];
  viewer?: Viewer;
}

// ---- Web links (the Web links section of the settings model) ----

export type WebLinkScope = "Admin" | "Own";
export interface WebLinkText {
  prefix: string;
  url: string;
}
export interface WebLinkRowView {
  /** Names the row in its list; the row's events carry it. */
  id: number;
  prefix: string;
  url: string;
  prefix_error: Message | null;
  url_error: Message | null;
}
export interface WebLinkListView {
  /** The viewer may edit the list; otherwise it is read-only. */
  editable: boolean;
  rows: WebLinkRowView[];
  /** What the add form holds. */
  new: WebLinkText;
  /** The removal awaiting the user's confirmation: the question and the confirming button's text. */
  removal: { id: number; question: Message; confirm: Message } | null;
  error: Message | null;
}
export interface WebLinksServerView {
  url: string;
  loading: boolean;
  load_error: Message | null;
  admin: WebLinkListView;
  own: WebLinkListView;
  test_path: string;
  /** What "try a path" found; `null` while the box is empty. */
  test: { url: string | null; matched: { scope: WebLinkScope; index: number } | null } | null;
  /** The own row "Add a web link for me…" added (its id), for the page to focus. */
  focused_own_row: number | null;
}
/** What the Server's 400 `invalid_web_links` names (`links[i].prefix` or `.url`). */
export interface WebLinkFieldError {
  index: number;
  field: "Prefix" | "Url";
  problem: "InvalidPrefix" | "InvalidUrl" | "DuplicatePrefix";
}
export type WebLinksFailure = { Rejected: WebLinkFieldError[] } | "Failed";

// ---- Server administration (the Admin section of the settings model) ----

export type ManagedBy = "Seed" | "Env";
export interface ManagedUser {
  password: ManagedBy | null;
  disabled: ManagedBy | null;
  rules: ManagedBy | null;
  exists: ManagedBy | null;
}

export type AccessEffect = "Allow" | "Deny";
export type AccessPermission = "Metadata" | "Content";
export interface RuleSpec {
  database: string;
  path: string | null;
  effect: AccessEffect;
  permission: AccessPermission;
}

export interface ServerRootSpec {
  scan_path: string;
  published_path: string;
  exclude: string[];
  global_exclude: boolean;
}
export interface ServerDatabaseSpec {
  name: string;
  transform: string | null;
  one_filesystem: boolean;
  schedule: string | null;
  roots: ServerRootSpec[];
}
export interface ServerRemapSuggestion {
  from: string;
  to: string;
}
export interface ServerFieldProblem {
  field: string;
  problem: string;
}

export type CredentialAction =
  | { ListTokens: { user: string } }
  | { RevokeToken: { user: string; id: number } }
  | { ListSessions: { user: string } }
  | { EndSession: { user: string; id: number } }
  | { CreateSignInLink: { user: string } };

/** Whose rules: the Guest, or a User (whatever their name). */
export type AccessPrincipal = "Guest" | { User: string };

export type AccessAction =
  | "ListDatabases"
  | { ListRules: { who: AccessPrincipal } }
  | { AddRule: { who: AccessPrincipal; rule: RuleSpec } }
  | { ReplaceRule: { who: AccessPrincipal; id: number; rule: RuleSpec } }
  | { DeleteRule: { who: AccessPrincipal; id: number } }
  | { Preview: { who: AccessPrincipal; database: string | null } }
  | { BrowseDirectories: { database: string; query: string } };

export type ServerDatabaseAction =
  | "List"
  | "GetExclude"
  | "Status"
  | { SetExclude: string[] }
  | { Create: ServerDatabaseSpec }
  | { Replace: ServerDatabaseSpec }
  | { Delete: { name: string } }
  | { TriggerUpdate: { name: string } }
  | { StopUpdate: { name: string } }
  | { History: { name: string } }
  | { SetRemapSuggestions: { name: string; rules: ServerRemapSuggestion[] } };

/** What the model asks of the Server (`AdminAction`); a password is the plain text. */
export type AdminAction =
  | "ListUsers"
  | { CreateUser: { name: string; password: string } }
  | { SetDisabled: { name: string; disabled: boolean } }
  | { ResetPassword: { name: string; password: string } }
  | { DeleteUser: { name: string } }
  | { Access: AccessAction }
  | { Databases: ServerDatabaseAction }
  | { Credentials: CredentialAction }
  | { GuestAccess: GuestAccessAction }
  | { PublicUrl: PublicUrlAction };

/** The Guest access switch's calls (`GuestAccessAction`). */
export type GuestAccessAction = "Get" | { Set: { enabled: boolean } };

/** The Public URL's calls (`PublicUrlAction`); an empty `url` clears it. */
export type PublicUrlAction = "Get" | { Set: { url: string } };

/** What an answer names it is for (`AdminCall`): the action without its passwords. */
export type AdminCall =
  | "ListUsers"
  | { CreateUser: { name: string } }
  | { SetDisabled: { name: string; disabled: boolean } }
  | { ResetPassword: { name: string } }
  | { DeleteUser: { name: string } }
  | { Access: AccessAction }
  | { Databases: ServerDatabaseAction }
  | { Credentials: CredentialAction }
  | { GuestAccess: GuestAccessAction }
  | { PublicUrl: PublicUrlAction };

/** A Transform a Database can have, as the model offers it (`transformPresets()`): the Transform ID of a preset, `null` for none and for a custom one. */
export interface TransformPresetChoice {
  preset: "None" | "AccentFolding" | "Custom";
  id: string | null;
}

export type ServerUpdateState = "Idle" | "Queued" | "Running" | "Failed" | "NeverUpdated" | "Unreadable";

export type AdminFailure =
  | "Unreachable"
  | "NotSignedIn"
  | "NotAllowed"
  | "UserExists"
  | "DatabaseExists"
  | "UpdateRunning"
  | "ExcludeManaged"
  | "DatabaseBusy"
  | "AdminProtected"
  | "GuestAccessLocked"
  | "PublicUrlLocked"
  | "PublicUrlNotAUrl"
  | "PublicUrlScheme"
  | "PublicUrlQueryOrFragment"
  | "NotFound"
  | "Invalid"
  | "ServerError";

/** What a successful Admin call returned (`AdminOutcome`). */
export type AdminOutcome =
  | "Done"
  | { GuestAccess: { enabled: boolean; locked: boolean; has_access: boolean | null } }
  | { PublicUrl: { url: string | null; locked: boolean; warning_http: boolean } }
  | { Users: { name: string; is_admin: boolean; disabled: boolean; managed: ManagedUser }[] }
  | { Tokens: { id: number; name: string; created: number }[] }
  | { Sessions: { id: number; expires: number }[] }
  | { SignInLink: { path: string; url: string | null; expires: number } }
  | { Databases: string[] }
  | { Rules: { id: number; rule: RuleSpec }[] }
  | {
      Preview: {
        database: string;
        access: "None" | "Full" | "Restricted";
        allow: { path: string; permission: AccessPermission }[];
        deny: string[];
        entries: number | null;
      }[];
    }
  | { Directories: { paths: string[]; truncated: boolean } }
  | {
      ServerDatabases: {
        spec: ServerDatabaseSpec;
        managed_by: ManagedBy | null;
        schedule_managed_by: ManagedBy | null;
        remap_suggestions: ServerRemapSuggestion[];
      }[];
    }
  | { ServerExclusions: { patterns: string[]; managed_by: ManagedBy | null } }
  | { ServerDatabaseStatuses: { name: string; state: ServerUpdateState; last_updated: number | null; entries: number; progress: Record<string, unknown> | null }[] }
  | { UpdateStarted: ServerUpdateState }
  | {
      ServerUpdateHistory: {
        name: string;
        records: {
          started: number;
          finished: number;
          duration_ms: number;
          trigger: "Manual" | "Schedule";
          /** The stored Error list is this Update's. */
          error_list: boolean;
          outcome:
            | { Succeeded: { entries: number; error_count: number; excluded_dirs: number; errors: { path: string; message: string }[] } }
            | { Failed: { why: string } };
        }[];
      };
    }
  | { Rejected: ServerFieldProblem[] };

export interface AdminUserView {
  name: string;
  is_admin: boolean;
  disabled: boolean;
  managed: ManagedUser;
  disabled_managed_reason: Message | null;
  password_managed_reason: Message | null;
  delete_managed_reason: Message | null;
  can_reset_password: boolean;
  can_disable: boolean;
  can_delete: boolean;
}

export interface AccessRuleView {
  id: number;
  database: string;
  path: string | null;
  effect: AccessEffect;
  permission: AccessPermission;
  note: Message | null;
}

export interface PreviewNode {
  path: string;
  depth: number;
  kind: { Allowed: AccessPermission } | "Denied";
}

export interface AccessRuleForm {
  id: number | null;
  database: string;
  path: string;
  effect: AccessEffect;
  permission: AccessPermission;
}
export interface AccessView {
  /** The inline rule form the model holds; it becomes `null` when the model closes it. */
  form: AccessRuleForm | null;
  databases: string[];
  user: string | null;
  /** The Guest's rules are edited (`user` is `null` then). */
  guest: boolean;
  database: string | null;
  rules: AccessRuleView[];
  overlap: boolean;
  preview: { database: string; access: "None" | "Full" | "Restricted"; entries: number | null; tree: PreviewNode[] }[] | null;
  preview_loading: boolean;
  picker: {
    database: string;
    path: string;
    parent: string | null;
    children: { name: string; path: string }[];
    loading: boolean;
    truncated: boolean;
    error: Message | null;
  } | null;
  error: Message | null;
  rules_managed_by: ManagedBy | null;
  managed_reason: Message | null;
}

export interface CredentialsView {
  user: string | null;
  tokens: ListedToken[];
  sessions: { id: number; expires: number }[];
  loading: boolean;
  error: Message | null;
  sign_in_link: { user: string; url: string; expires: number } | null;
}

export interface ServerDatabaseView {
  spec: ServerDatabaseSpec;
  managed_by: ManagedBy | null;
  managed_reason: Message | null;
  read_only: boolean;
  schedule_managed_by: ManagedBy | null;
  schedule_managed_reason: Message | null;
  schedule_read_only: boolean;
  state: ServerUpdateState | null;
  last_updated: number | null;
  entries: number | null;
  update: UpdateRowView;
  update_details: { label: Message; value: Message }[];
  history: {
    started: number;
    finished: number;
    duration_ms: number;
    trigger: "Manual" | "Schedule";
    succeeded: boolean;
    entries: number | null;
    error_count: number;
    excluded_dirs: number;
    errors: { path: string; message: string }[];
    failure: string | null;
    /** The stored Error list is this Update's. */
    error_list: boolean;
  }[];
  remap_suggestions: ServerRemapSuggestion[];
  /** An unsaved edit of those, as the model holds it. */
  remap_draft: ServerRemapSuggestion[] | null;
  /** Why that was not saved, and what the Server found wrong with it. */
  remap_error: Message | null;
  remap_problems: ServerFieldProblem[];
  /** Grows with each refusal; 0 when there is none. */
  remap_refused: number;
}

export interface ServerDatabaseForm {
  replaces: boolean;
  spec: ServerDatabaseSpec;
}
export interface ServerDatabasesView {
  /** The inline Database form the model holds; it becomes `null` when the model closes it. */
  form: ServerDatabaseForm | null;
  global_exclusions: {
    block: { patterns: string[]; error: Message | null; add_text: string; hint: Message; update_all_enabled: boolean };
    pattern_errors: (string | null)[];
    managed_by: ManagedBy | null;
    managed_reason: Message | null;
    read_only: boolean;
    loaded: boolean;
  };
  databases: ServerDatabaseView[];
  loading: boolean;
  error: Message | null;
  field_errors: ServerFieldProblem[];
  pending_delete: string | null;
  saved: number;
}

/** The Admin's "Guest access" switch. */
export interface GuestAccessView {
  enabled: boolean;
  locked: boolean;
  locked_reason: Message | null;
  /** "The Guest can see nothing yet". */
  hint: Message | null;
  loaded: boolean;
  loading: boolean;
  error: Message | null;
}

/** The Admin's "Public URL" field. */
export interface PublicUrlView {
  /** The address as the Server holds it; empty when unset. */
  url: string;
  /** What the field shows: the text typed or on its way, else `url`. */
  text: string;
  locked: boolean;
  locked_reason: Message | null;
  /** Always shown under the field. */
  hint: Message;
  /** "Links over http can't be copied with one click on other machines", while the address is `http`. */
  warning: Message | null;
  loaded: boolean;
  loading: boolean;
  error: Message | null;
}

export interface NewUserForm {
  name: string;
  password: string;
}

export interface PasswordResetForm {
  user: string;
  password: string;
}

export interface AdminServerView {
  server: string;
  users: AdminUserView[];
  loading: boolean;
  error: Message | null;
  pending_delete: string | null;
  /** The "Add User" form as last reported, and why it was refused. */
  new_user: NewUserForm | null;
  new_user_error: Message | null;
  /** The open "Reset password" form. */
  password_reset: PasswordResetForm | null;
  password_reset_error: Message | null;
  /** Who the Access rules can be edited for: the Guest first, then the Users. */
  access_principals: AccessPrincipal[];
  guest_access: GuestAccessView;
  public_url: PublicUrlView;
  access: AccessView;
  databases: ServerDatabasesView;
  credentials: CredentialsView;
}

export interface AdminView {
  servers: AdminServerView[];
}

// ---- The add-folder wizard (`FolderWizardView` of the settings model) ----

export type FolderWizardStep = "Folder" | "WhereItShows" | "WhatToSkip" | "WebLink";
export type SkipPreset = "Git" | "NodeModules" | "Caches" | "Thumbnails";
export type SourceChoice = "New" | { Existing: string };

export interface FolderEntry {
  name: string;
  symlink: boolean;
  hidden: boolean;
}

/** The host's answer to `BrowseFolder`: `GET /api/v1/admin/browse`, folders only. */
export interface FolderListing {
  path: string;
  parent: string | null;
  entries: FolderEntry[];
  truncated: boolean;
}
export type BrowseFailure = "NotFound" | "NotADirectory" | "PermissionDenied" | "InvalidPath" | "Failed";

export interface FolderWizardView {
  server: string;
  editing: { database: string; root: number } | null;
  step: FolderWizardStep;
  can_back: boolean;
  can_next: boolean;
  next_blocked: Message | null;
  can_finish: boolean;
  finish_blocked: Message | null;
  finishing: boolean;
  database_saved: boolean;
  error: Message | null;
  folder: {
    path: string | null;
    loading: boolean;
    error: Message | null;
    breadcrumbs: { name: string; path: string }[];
    parent: string | null;
    entries: FolderEntry[];
    truncated: boolean;
    server_error: Message | null;
  };
  where_it_shows: {
    databases: string[];
    source: SourceChoice;
    source_locked: boolean;
    new_name: string;
    new_name_error: Message | null;
    published: string;
    published_error: Message | null;
    example_hit: string;
    server_error: Message | null;
  };
  what_to_skip: {
    presets: { preset: SkipPreset; on: boolean }[];
    patterns: string[];
    add_text: string;
    add_error: Message | null;
    sample: string[];
    sample_total: number;
    server_error: Message | null;
  };
  web_link: {
    prefix: string;
    url: string;
    prefix_error: Message | null;
    url_error: Message | null;
    will_add: boolean;
    replaces: boolean;
    server_error: Message | null;
  };
}

/** What following a Hit link's address gives, as the model decides it (`hitLinkRoute`): the link and where it leads. */
export interface FollowedHitLink {
  link: { database: string; published_path: string } | null;
  route: "open" | "sign_in" | "gone";
}
