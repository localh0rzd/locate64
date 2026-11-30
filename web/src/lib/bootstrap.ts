import { apiUrl, serverKey } from "./base";
import { JSON_WRITE_HEADERS } from "./http";

export interface Session {
  username: string;
  admin: boolean;
  /** Source specs for the model: the Server's Databases. */
  sources: { id: string; server: string; display_name: string }[];
}

export type BootResult = { state: "ready"; session: Session } | { state: "sign-in" } | { state: "error" };

/** Who is signed in and what they can search: `GET /api/v1/user` and `/api/v1/databases`. */
export async function loadSession(fetcher: typeof fetch, base: string): Promise<BootResult> {
  try {
    const user = await fetcher(apiUrl(base, "api/v1/user"), { credentials: "same-origin" });
    if (user.status === 401) return { state: "sign-in" };
    if (!user.ok) return { state: "error" };
    const who = (await user.json()) as { username: string; is_admin: boolean };
    const databases = await fetcher(apiUrl(base, "api/v1/databases"), { credentials: "same-origin" });
    if (!databases.ok) return { state: "error" };
    const list = (await databases.json()) as { name: string }[];
    const server = serverKey(base);
    return {
      state: "ready",
      session: {
        username: who.username,
        admin: who.is_admin,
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
    const seconds = Number(response.headers.get("retry-after"));
    return { ok: false, retryAfter: response.status === 429 && Number.isFinite(seconds) && seconds > 0 ? Math.ceil(seconds) : null };
  } catch {
    return { ok: false, retryAfter: null };
  }
}
