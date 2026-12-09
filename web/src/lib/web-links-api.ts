import { apiUrl } from "./base";
import { JSON_WRITE_HEADERS } from "./http";
import type { AdminApi } from "./admin-api";
import type { WebLinkFieldError, WebLinkScope, WebLinkText, WebLinksFailure } from "./types";

/** What a call to the Web links endpoints came to: the answer, or why there is none. */
export type WebLinksCall<T> = { Ok: T } | { Err: "NotSignedIn" | "Failed" };

const SESSION = { credentials: "same-origin" } as const;

function linksOf(value: unknown): WebLinkText[] | null {
  if (!Array.isArray(value)) return null;
  const out: WebLinkText[] = [];
  for (const entry of value) {
    if (typeof entry?.prefix !== "string" || typeof entry?.url !== "string") return null;
    out.push({ prefix: entry.prefix, url: entry.url });
  }
  return out;
}

/** `GET /api/v1/web-links`: the Admin's links and the User's own (a Guest's answer has no own list). */
export async function loadWebLinks(api: AdminApi): Promise<WebLinksCall<{ admin: WebLinkText[]; own: WebLinkText[] }>> {
  try {
    const response = await api.fetch(apiUrl(api.base, "api/v1/web-links"), SESSION);
    if (response.status === 401) return { Err: "NotSignedIn" };
    if (!response.ok) return { Err: "Failed" };
    const body = (await response.json()) as { admin?: unknown; own?: unknown } | null;
    const admin = linksOf(body?.admin);
    const own = body?.own == null ? [] : linksOf(body.own);
    return admin && own ? { Ok: { admin, own } } : { Err: "Failed" };
  } catch {
    return { Err: "Failed" };
  }
}

/** The field errors of an `invalid_web_links` body: `links[i].prefix` or `links[i].url`; other entries are left out. */
function fieldErrors(body: unknown): WebLinkFieldError[] {
  const errors = (body as { args?: { errors?: unknown } } | null)?.args?.errors;
  if (!Array.isArray(errors)) return [];
  const problems = { invalid_prefix: "InvalidPrefix", invalid_url: "InvalidUrl", duplicate_prefix: "DuplicatePrefix" } as const;
  const out: WebLinkFieldError[] = [];
  for (const e of errors) {
    const match = /^links\[(\d+)\]\.(prefix|url)$/.exec(String(e?.field));
    const problem = problems[e?.problem as keyof typeof problems];
    if (match && problem) out.push({ index: Number(match[1]), field: match[2] === "prefix" ? "Prefix" : "Url", problem });
  }
  return out;
}

/** `PUT /api/v1/admin/web-links` or `PUT /api/v1/web-links/own`: replaces a list; the model's `Result<(), WebLinksFailure>`, or `"NotSignedIn"`. */
export async function storeWebLinks(
  api: AdminApi,
  scope: WebLinkScope,
  links: WebLinkText[],
): Promise<"NotSignedIn" | { Ok: null } | { Err: WebLinksFailure }> {
  const path = scope === "Admin" ? "api/v1/admin/web-links" : "api/v1/web-links/own";
  try {
    const response = await api.fetch(apiUrl(api.base, path), {
      method: "PUT",
      headers: JSON_WRITE_HEADERS,
      body: JSON.stringify({ links: links.map((l) => ({ prefix: l.prefix, url: l.url })) }),
      ...SESSION,
    });
    if (response.status === 401) return "NotSignedIn";
    if (response.ok) return { Ok: null };
    if (response.status === 400) {
      const body = (await response.json().catch(() => null)) as { code?: unknown } | null;
      if (body?.code === "invalid_web_links") return { Err: { Rejected: fieldErrors(body) } };
    }
    return { Err: "Failed" };
  } catch {
    return { Err: "Failed" };
  }
}
