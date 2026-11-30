import type { Language, PlatformJson } from "./types";

export interface NavigatorLike {
  language?: string;
  connection?: { saveData?: boolean; effectiveType?: string };
}

/** The catalog language for a BCP 47 tag ("de-AT" is German); English otherwise. */
export function languageFromTag(tag: string | undefined): Language {
  return tag?.toLowerCase().split("-")[0] === "de" ? "de" : "en";
}

/** Data Saver on, or a 2G-class connection: the model never starts a sync by itself then. */
export function isMetered(nav: NavigatorLike): boolean {
  const c = nav.connection;
  return !!c && (c.saveData === true || c.effectiveType === "slow-2g" || c.effectiveType === "2g");
}

export interface PlatformInputs {
  navigator: NavigatorLike;
  timeZone: string | null;
  serverName: string | null;
  /** The signed-in User's `content` Permission. */
  contentPermission: boolean;
  /** A language the User chose earlier; wins over the browser's. */
  chosenLanguage?: Language | null;
}

/** The `Platform` the web host passes to the model. */
export function buildPlatform(inputs: PlatformInputs): PlatformJson {
  return {
    web: true,
    local_search: false,
    content_permission: inputs.contentPermission,
    metered_connection: isMetered(inputs.navigator),
    server_name: inputs.serverName,
    language: inputs.chosenLanguage ?? languageFromTag(inputs.navigator.language),
    time_zone: inputs.timeZone,
  };
}
