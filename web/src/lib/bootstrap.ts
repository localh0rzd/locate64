import { apiUrl, serverKey } from "./base";
import { JSON_WRITE_HEADERS, fetchServerInfo, retryAfterSeconds } from "./http";
import type { Viewer } from "./types";

export interface Session {
  /** The signed-in User; `null` for the Guest. */
  username: string | null;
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

export type BootResult = { state: "ready"; session: Session } | { state: "sign-in" } | { state: "error" };

/**
 * Who is looking and what they can search: `GET /api/v1/server-info`, `/api/v1/user` and
 * `/api/v1/databases`. A request with no credentials is the Guest (`{"guest": true}`), who gets the
 * search window only when the Server says the Guest can see a Database; else the sign-in page.
 */
export async function loadSession(fetcher: typeof fetch, base: string): Promise<BootResult> {
  try {
    const [info, user] = await Promise.all([
      fetchServerInfo(fetcher, base),
      fetcher(apiUrl(base, "api/v1/user"), { credentials: "same-origin" }),
    ]);
    if (user.status === 401) return { state: "sign-in" };
    if (!user.ok) return { state: "error" };
    const who = (await user.json()) as { username?: string; is_admin?: boolean; guest?: boolean };
    const guest = who.guest === true;
    if (guest && info?.guestHasAccess !== true) return { state: "sign-in" };
    const databases = await fetcher(apiUrl(base, "api/v1/databases"), { credentials: "same-origin" });
    if (databases.status === 401) return { state: "sign-in" };
    if (!databases.ok) return { state: "error" };
    const list = (await databases.json()) as { name: string; content?: boolean }[];
    const server = serverKey(base);
    return {
      state: "ready",
      session: {
        username: guest ? null : (who.username ?? null),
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
