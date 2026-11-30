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
  selected: boolean;
}

export interface UpdateRowView {
  line: Message | null;
  can_start: boolean;
  can_stop: boolean;
  stop_needs_confirmation: boolean;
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
  search_locally: unknown;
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

export interface Header {
  server_name: string | null;
  user_menu: string[];
  languages: { language: Language; selected: boolean }[];
}

export interface ViewState {
  query: string;
  mode: "StartPanel" | "Results";
  rows: Row[];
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
  warning: Message | null;
  elapsed_ms: number | null;
  /** `elapsed_ms` as native's status bar words it. */
  elapsed_text: string | null;
  /** The size the Server's thumbnail endpoint is asked for (128, 256 or 512), in Thumbnails view. */
  thumbnail_bucket: number | null;
  complete: boolean;
  query_error: Message | null;
  notice: Message | null;
  selection: { count: number; total_size: number };
  selection_status: Message | null;
  streaming: { progress: Message } | null;
  scroll_top: number;
  new_above: number;
  actions: ActionItem[];
  context_menu: ActionItem[];
  context_menu_open: boolean;
  focus: "Query" | "Results" | "Panel";
  focused_hit: { source: string; published_path: string } | null;
  view_mode: ViewMode;
  preview_open: boolean;
  preview_width: number;
  preview_target: Row | null;
  thumbnail_size: number | null;
  saved_search_notice: Message | null;
  active_saved_search: SavedSearchKey | null;
  save_targets: SavedSearchStore[];
  can_save: boolean;
  start_panel: StartPanel | null;
  header: Header | null;
  /** The phone layout is in force (`Platform.phone`). */
  phone: boolean;
  /** On a phone, the sheet that covers the results (at most one). */
  sheet: "Sources" | "Preview" | null;
  /** The view modes the switcher offers (no Details on a phone). */
  view_modes: ViewMode[];
  /** The History entry the arrow keys highlight (kept by the host, as native's `Keyboard` does). */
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
  | { Download: { targets: ActionTarget[] } }
  | { StartUpdate: { source: string } }
  | { StopUpdate: { source: string } }
  | { NotifyUpdate: { source: string; server: string | null; outcome: "Succeeded" | "Failed" | "Cancelled" } }
  | { SetLanguage: { language: Language } }
  | { UserMenuAction: { item: string; server: string | null } }
  // Native-only or local-search commands: nothing to do here.
  | { Open: unknown }
  | { OpenFolder: unknown }
  | { OpenWith: unknown }
  | { CopyAsFile: unknown }
  | { DragOut: unknown }
  | { CheckPathsExist: unknown }
  | { LookUpExportSize: unknown }
  | { SyncSource: unknown }
  | { CancelSync: unknown }
  | { DiscardSyncedIndex: unknown }
  | { RunLocalSearch: unknown };

export interface Model {
  dispatch(eventJson: string): string;
  view(): string;
  /** Whether the model acts on this `KeyPressed` event's key now. */
  claims_key(eventJson: string): boolean;
}

export interface PlatformJson {
  web: true;
  local_search: false;
  content_permission: boolean;
  metered_connection: boolean;
  phone: boolean;
  server_name: string | null;
  language: Language;
  time_zone: string | null;
  history_limit?: number;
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

export type SettingsSection =
  | "Databases"
  | "Servers"
  | "Schedule"
  | "Thumbnails"
  | "Protocol"
  | "Remap"
  | "Appearance"
  | "History"
  | "ApiTokens"
  | "SavedSearches"
  | "SearchLocally"
  | "Admin";

export interface RemapServerView {
  url: string;
  /** The add-a-rule row, kept by the model. */
  new_from: string;
  new_to: string;
  rules: { from: string; to: string; target_warning: Message | null }[];
  error: Message | null;
  test_path: string;
  test: { matched: number | null; result: string } | null;
}

/** The part of the settings model's `ViewState` the non-Admin web sections read. */
export interface SettingsViewState {
  sections: SettingsSection[];
  remap: { first_match_wins: Message; servers: RemapServerView[] };
  appearance: { theme: Theme; language: Language; language_from_os: boolean; color_scheme: "Light" | "Dark" };
  history: { limit: number; limit_text: string; limit_error: Message | null; clear_pending: boolean };
  own_tokens: { tokens: ListedToken[]; loading: boolean; error: Message | null; revoking: number[] } | null;
}

/** The commands the web host executes for the non-Admin sections (`SettingsWindowCommand`). */
export type SettingsCommand =
  | "LoadPreferences"
  | "ListOwnTokens"
  | "ClearHistory"
  | { StorePreferences: StoredPreferences }
  | { LoadRemapRules: { server: string } }
  | { StoreRemapRules: { server: string; rules: RemapRuleText[] } }
  | { RevokeOwnToken: { id: number } }
  | { ThemeChanged: { theme: Theme } }
  | { ColorSchemeChanged: { scheme: "Light" | "Dark" } }
  | { LanguageChanged: { language: Language } };
// The model emits others too (native-only ones, the Admin sections' calls of
// settings-window/17 pass B); the host leaves those alone.

export interface SettingsModel {
  dispatch(eventJson: string): string;
  drain_commands(): string;
  view(): string;
}

export interface SettingsPlatformJson {
  web: true;
  local_search: false;
  remap_servers: string[];
  os_language: string | null;
  admin_servers: string[];
}
