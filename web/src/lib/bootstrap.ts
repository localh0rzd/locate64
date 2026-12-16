import { apiUrl, serverKey } from "./base";
import { JSON_WRITE_HEADERS, errorCode, fetchServerInfo, retryAfterSeconds } from "./http";
import type { Viewer } from "./types";

/** How `GET /api/v1/user` says the User is signed in. */
export const SIGN_IN_KINDS = ["session", "token", "trusted_header", "cloudflare_access"] as const;
export type SignInKind = (typeof SIGN_IN_KINDS)[number];

/** The `sign_in` of a `GET /api/v1/user` answer; `null` when it is absent or something the Server never says. */
export function signInKindOf(who: unknown): SignInKind | null {
  const kind = (who as { sign_in?: unknown } | null)?.sign_in;
  return SIGN_IN_KINDS.find((k) => k === kind) ?? null;
}

export interface Session {
  /** How the User is signed in; `null` for the Guest or a Server that does not say. */
  signIn: SignInKind | null;
  /** The signed-in User; `null` for the Guest. */
  username: string | null;
  /** The provider account behind an admin-group OIDC sign-in; `null` otherwise. */
  oidcAccount: string | null;
  viewer: Viewer;
  admin: boolean;
  /** `server-info.name`, when the Server told it. */
  serverName: string | null;
  /** Source specs for the model: the Server's Databases. */
  sources: { id: string; server: string; display_name: string }[];
  /** The model's `content_permission` input (see `contentPermissionOf`). */
  contentPermission: boolean;
}

/**
 * The `content_permission` input from the Databases list: one flag for the window, true when some listed Database says
 * `content`. A list without the field (an older Server) leaves it to the Server's per-path 403, which stays the final "no".
 */
export function contentPermissionOf(list: { content?: boolean }[]): boolean {
  return list.some((d) => d.content !== false);
}

export type BootResult = { state: "ready"; session: Session } | { state: "sign-in"; setupRequired: boolean; oidc: boolean } | { state: "error" };

/**
 * Who is looking and what they can search: `GET /api/v1/server-info`, `/api/v1/user` and
 * `/api/v1/databases`. A request with no credentials is the Guest (`{"guest": true}`), who gets the
 * search window only when the Server says the Guest can see a Database; else the sign-in page.
 */
export async function loadSession(fetcher: typeof fetch, base: string): Promise<BootResult> {
  let setupRequired = false;
  let oidc = false;
  try {
    const [info, user] = await Promise.all([
      fetchServerInfo(fetcher, base),
      fetcher(apiUrl(base, "api/v1/user"), { credentials: "same-origin" }),
    ]);
    setupRequired = info?.setupRequired === true;
    oidc = info?.signInMethods.includes("oidc") === true;
    if (user.status === 401) return { state: "sign-in", setupRequired, oidc };
    if (!user.ok) return { state: "error" };
    const who = (await user.json()) as { username?: string; is_admin?: boolean; guest?: boolean; sign_in?: string; oidc_account?: string };
    const guest = who.guest === true;
    if (guest && info?.guestHasAccess !== true) return { state: "sign-in", setupRequired, oidc };
    const databases = await fetcher(apiUrl(base, "api/v1/databases"), { credentials: "same-origin" });
    if (databases.status === 401) return { state: "sign-in", setupRequired, oidc };
    if (!databases.ok) return { state: "error" };
    const list = (await databases.json()) as { name: string; content?: boolean }[];
    const server = serverKey(base);
    return {
      state: "ready",
      session: {
        signIn: guest ? null : signInKindOf(who),
        username: guest ? null : (who.username ?? null),
        oidcAccount: guest || typeof who.oidc_account !== "string" ? null : who.oidc_account,
        viewer: guest ? "guest" : "user",
        admin: !guest && who.is_admin === true,
        serverName: info?.name ?? null,
        contentPermission: contentPermissionOf(list),
        sources: list.map((d) => ({ id: d.name, server, display_name: d.name })),
      },
    };
  } catch {
    return { state: "error" };
  }
}

export type SignInResult = { ok: true } | { ok: false; retryAfter: number | null };

/** Signs in with a password. A refusal says how long to wait when the Server rate-limited it (429 `Retry-After`). */
export async function signIn(fetcher: typeof fetch, base: string, username: string, password: string): Promise<SignInResult> {
  try {
    const response = await fetcher(apiUrl(base, "api/v1/session"), {
      method: "POST",
      headers: JSON_WRITE_HEADERS,
      body: JSON.stringify({ username, password }),
      credentials: "same-origin",
    });
    if (response.ok) return { ok: true };
    return { ok: false, retryAfter: response.status === 429 ? retryAfterSeconds(response) : null };
  } catch {
    return { ok: false, retryAfter: null };
  }
}

export type SetupResult = { ok: true } | { ok: false; reason: "token" | "other" };

/** Sets the first Admin password with the one-time setup token (`POST /api/v1/setup/admin-password`). */
export async function setAdminPassword(fetcher: typeof fetch, base: string, token: string, password: string): Promise<SetupResult> {
  try {
    const response = await fetcher(apiUrl(base, "api/v1/setup/admin-password"), {
      method: "POST",
      headers: JSON_WRITE_HEADERS,
      body: JSON.stringify({ token, password }),
      credentials: "same-origin",
    });
    if (response.ok) return { ok: true };
    return { ok: false, reason: response.status === 403 && (await errorCode(response)) === "invalid_setup_token" ? "token" : "other" };
  } catch {
    return { ok: false, reason: "other" };
  }
}

/** The Server's Public URL from `GET /api/v1/version`: `null` when unset, `undefined` when it could not be read. */
export async function loadPublicUrl(fetcher: typeof fetch, base: string): Promise<string | null | undefined> {
  try {
    const response = await fetcher(apiUrl(base, "api/v1/version"), { credentials: "same-origin" });
    if (!response.ok) return undefined;
    const url = ((await response.json()) as { public_url?: unknown }).public_url;
    return typeof url === "string" && url !== "" ? url : null;
  } catch {
    return undefined;
  }
}

/**
 * The Public URL as the page knows it. Unknown (a failed read) is kept apart from unset: `current()` answers at once
 * (the copy must stay inside the click) and, while unknown, reads it again in the background.
 */
export class PublicUrlCache {
  private value: string | null | undefined;
  private reads = 0;
  constructor(
    private fetcher: typeof fetch,
    private base: string,
  ) {}
  /** Reads it again; a read that a later one overtook is dropped. */
  async refresh(): Promise<void> {
    const read = ++this.reads;
    const value = await loadPublicUrl(this.fetcher, this.base);
    // a failed refresh keeps what was known
    if (read === this.reads && value !== undefined) this.value = value;
  }
  current(): string | null {
    if (this.value === undefined) void this.refresh();
    return this.value ?? null;
  }
}
