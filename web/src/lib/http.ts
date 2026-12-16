import { apiUrl } from "./base";

/** Every state-changing request carries this header (`x-locate64-csrf`); the Server refuses cookie-authenticated writes without it. */
export const CSRF_HEADER = "x-locate64-csrf";

export const JSON_WRITE_HEADERS = { "content-type": "application/json", [CSRF_HEADER]: "1" } as const;
export const WRITE_HEADERS = { [CSRF_HEADER]: "1" } as const;

/** `Retry-After` of a response in whole seconds (rounded up), or `null` when it is absent or not a positive number. */
export function retryAfterSeconds(response: Response): number | null {
  const header = response.headers.get("retry-after");
  const seconds = header === null || header.trim() === "" ? Number.NaN : Number(header);
  return Number.isFinite(seconds) && seconds > 0 ? Math.ceil(seconds) : null;
}

/** What `GET /api/v1/server-info` says that the web app uses; a field the Server does not give is `null`. */
export interface ServerInfo {
  name: string | null;
  guestHasAccess: boolean | null;
  /** The Admin has no password yet: the setup page, not the sign-in page. `null` for an older Server. */
  setupRequired: boolean | null;
  /** How the Server lets Users sign in (`password`, `oidc`); empty for an older Server that does not say. */
  signInMethods: string[];
}

/** Reads `GET /api/v1/server-info`; `null` when the Server cannot be asked or answers no success. */
export async function fetchServerInfo(fetcher: typeof fetch, base: string): Promise<ServerInfo | null> {
  try {
    const response = await fetcher(apiUrl(base, "api/v1/server-info"), { credentials: "same-origin" });
    if (!response.ok) return null;
    const info = (await response.json()) as { name?: unknown; guest_has_access?: unknown; setup_required?: unknown; sign_in_methods?: unknown } | null;
    return {
      name: typeof info?.name === "string" && info.name !== "" ? info.name : null,
      guestHasAccess: typeof info?.guest_has_access === "boolean" ? info.guest_has_access : null,
      setupRequired: typeof info?.setup_required === "boolean" ? info.setup_required : null,
      signInMethods: Array.isArray(info?.sign_in_methods) ? info.sign_in_methods.filter((m): m is string => typeof m === "string") : [],
    };
  } catch {
    return null;
  }
}

/** The Server's error code of a failed response (`{"code": …}`), if it sent one. */
export async function errorCode(response: Response): Promise<string | null> {
  try {
    const body = (await response.clone().json()) as { code?: unknown };
    return typeof body.code === "string" ? body.code : null;
  } catch {
    return null;
  }
}
