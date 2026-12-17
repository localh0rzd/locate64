import type { Language, PlatformJson, SettingsPlatformJson, Viewer } from "./types";

export interface NavigatorLike {
  language?: string;
  connection?: { saveData?: boolean; effectiveType?: string };
}

/** The catalog language for a BCP 47 tag ("de-AT" is German); English otherwise. */
export function languageFromTag(tag: string | undefined): Language {
  return tag?.toLowerCase().split("-")[0] === "de" ? "de" : "en";
}

/** Data Saver on, or a 2G or 3G connection: the model never starts a sync by itself then. */
export function isMetered(nav: NavigatorLike): boolean {
  const c = nav.connection;
  return !!c && (c.saveData === true || c.effectiveType === "slow-2g" || c.effectiveType === "2g" || c.effectiveType === "3g");
}

/** Screens up to this width (CSS pixels) get the phone layout. */
export const PHONE_MAX_WIDTH_PX = 640;
/** So do touch screens up to this height: a phone on its side. The same 500px is the `@media` in app.css that lays it out in short bands: keep the two together. */
export const PHONE_MAX_HEIGHT_PX = 500;
export const PHONE_QUERY = `(max-width: ${PHONE_MAX_WIDTH_PX}px), (max-height: ${PHONE_MAX_HEIGHT_PX}px) and (pointer: coarse)`;

export interface PlatformInputs {
  navigator: NavigatorLike;
  timeZone: string | null;
  serverName: string | null;
  /** The viewer's (User or Guest) `content` Permission. */
  contentPermission: boolean;
  /** The screen is a phone's (`PHONE_QUERY` matched): the model then lays the window out in sheets. */
  phone?: boolean;
  /** A language the User chose earlier; wins over the browser's. */
  chosenLanguage?: Language | null;
  /** The History limit of Settings (null: the model's default). */
  historyLimit?: number | null;
  /** The Guest, or a signed-in User (the default). */
  viewer?: Viewer;
  /** The signed-in User's name (`null` for the Guest): the header shows it. */
  user?: string | null;
  /** The provider account behind an admin-group OIDC sign-in (`GET /api/v1/user` `oidc_account`). */
  oidcAccount?: string | null;
  /** The browser can sync a Database into OPFS and search it in a Worker (`canSearchLocally`); the model then offers "Search locally". */
  localSearch?: boolean;
}

/** What the page has to offer for local search: a Worker for the engine, WebAssembly to run it, and OPFS to keep the Chunks in. */
export function canSearchLocally(env: { Worker?: unknown; WebAssembly?: unknown; storage?: { getDirectory?: unknown } }): boolean {
  return !!env.Worker && !!env.WebAssembly && typeof env.storage?.getDirectory === "function";
}

/** The `Platform` the web host passes to the model. */
export function buildPlatform(inputs: PlatformInputs): PlatformJson {
  return {
    web: true,
    local_search: inputs.localSearch === true,
    content_permission: inputs.contentPermission,
    metered_connection: isMetered(inputs.navigator),
    phone: inputs.phone ?? false,
    server_name: inputs.serverName,
    language: inputs.chosenLanguage ?? languageFromTag(inputs.navigator.language),
    time_zone: inputs.timeZone,
    ...(inputs.historyLimit == null ? {} : { history_limit: inputs.historyLimit }),
    ...(inputs.viewer === "guest" ? { viewer: "guest" as const } : {}),
    ...(inputs.user ? { user: inputs.user } : {}),
    ...(inputs.oidcAccount ? { oidc_account: inputs.oidcAccount } : {}),
  };
}

export interface SettingsPlatformInputs {
  navigator: NavigatorLike;
  /** The Server this page belongs to (`serverKey(base)`): the one whose Remap rules the browser keeps. */
  server: string;
  /** The signed-in User is the Server's Admin (`GET /api/v1/user`). */
  admin: boolean;
  viewer?: Viewer;
  /** The same answer the search window's platform got (`canSearchLocally`, and not the Guest): the page then has the "Search locally" section. */
  localSearch?: boolean;
}

/** The settings model's `Platform` on the web. */
export function buildSettingsPlatform(inputs: SettingsPlatformInputs): SettingsPlatformJson {
  return {
    web: true,
    local_search: inputs.localSearch === true,
    remap_servers: [inputs.server],
    os_language: inputs.navigator.language ?? null,
    admin_servers: inputs.admin ? [inputs.server] : [],
    ...(inputs.viewer === "guest" ? { viewer: "guest" as const } : {}),
  };
}
