/** The longest `return` the Server's login route accepts (characters). */
const MAX_RETURN_CHARS = 512;

/** `return` for the login route: a local path below the base the Server accepts (no `@`, short); too long a one gives up the hash, the query, then the path. */
function returnPath(base: string, location: { pathname: string; search: string; hash: string }): string {
  const basePath = new URL(base).pathname;
  const below = location.pathname.startsWith(basePath) ? location.pathname.slice(basePath.length - 1) : location.pathname;
  const path = below.startsWith("/") ? below : "/" + below;
  const kept = location.search.slice(1).split("&").filter((p) => p !== "" && !/^(sign-in(-error)?|signed-out)(=|$)/.test(p));
  const query = kept.length ? "?" + kept.join("&") : "";
  const clean = (s: string) => s.replace(/@/g, "%40").replace(/\\/g, "%5C");
  for (const candidate of [path + query + location.hash, path + query, path]) {
    const c = clean(candidate);
    if (c.length <= MAX_RETURN_CHARS && !/[\s\p{Cc}]/u.test(c) && !c.startsWith("//")) return c;
  }
  return "/";
}

/** The address that sends the browser to the OIDC provider and back to where the User is. */
export function oidcLoginUrl(base: string, location: { pathname: string; search: string; hash: string }): string {
  return new URL("api/v1/oidc/login?return=" + encodeURIComponent(returnPath(base, location)), base).toString();
}

export type SignInEntry = "setup" | "form" | "redirect" | "button";

/**
 * What the sign-in page does: the setup page while the Admin has no password; the password form when OIDC is off or
 * `?sign-in=password` asks for it (the Admin signs in through OIDC only by the Server's admin group); else the redirect to the provider, or,
 * `holdRedirect` (after a sign-out or a failed sign-in, where the provider would just sign the User in again), the card
 * with one "Sign in" button.
 */
export function signInEntry(o: { setupRequired: boolean; oidc: boolean; search: string; holdRedirect: boolean }): SignInEntry {
  if (o.setupRequired) return "setup";
  if (!o.oidc || new URLSearchParams(o.search).get("sign-in") === "password") return "form";
  return o.holdRedirect ? "button" : "redirect";
}

/** Takes the parameter `name` (`name` or `name=value`) out of `search`: its raw value (`null` without `=`) and the query that remains; `null` when it is absent. */
function takeParam(search: string, name: string): { raw: string | null; search: string } | null {
  const parts = search.slice(1).split("&");
  const found = parts.find((p) => p === name || p.startsWith(name + "="));
  if (found === undefined) return null;
  const rest = parts.filter((p) => p !== found && p !== "");
  return { raw: found.includes("=") ? found.slice(name.length + 1) : null, search: rest.length ? "?" + rest.join("&") : "" };
}

/** The `sign-in-error` code the Server's callback left in the address, with the query that remains; `null` when there is none. */
export function signInErrorOf(search: string): { code: string; search: string } | null {
  const taken = takeParam(search, "sign-in-error");
  if (taken === null) return null;
  const raw = taken.raw ?? "";
  let code = raw;
  try {
    code = decodeURIComponent(raw);
  } catch {
    // a malformed escape: the raw text is as good a code as any (it only picks a message)
  }
  return { code, search: taken.search };
}

/** Whether the address says the provider sent the browser back after a sign-out (`?signed-out`), with the query that remains. */
export function signedOutOf(search: string): { search: string } | null {
  const taken = takeParam(search, "signed-out");
  return taken === null ? null : { search: taken.search };
}

/** Not a code of the Server: the page itself says a login came back signed out (the session cookie did not stick). */
export const SESSION_LOST = "session_lost";

const SSO_MESSAGES = new Map([
  [SESSION_LOST, "ui-sso-session-lost"],
  ["oidc_denied", "ui-sso-denied"],
  ["oidc_user_not_allowed", "ui-sso-not-allowed"],
  ["oidc_setup_required", "ui-sso-setup-required"],
  ["oidc_provider_error", "ui-sso-provider-error"],
  ["too_many_logins", "ui-sso-too-many"],
]);

/** The message id for a `sign-in-error` code; any code, known or not, gets one. */
export function ssoMessageId(code: string): string {
  return SSO_MESSAGES.get(code) ?? "ui-sso-failed";
}

// The login the page started and has not seen come back signed in: when the Server's session cookie does not stick
// (a Secure cookie over http, a path mismatch), going to the provider again would loop for ever.
const STARTED_KEY = "locate64:oidc-login-started";
const LOOP_WINDOW_MS = 60_000;

export function markLoginStarted(storage: Pick<Storage, "setItem">, now: number): void {
  try {
    storage.setItem(STARTED_KEY, String(now));
  } catch {
    // no storage: no guard
  }
}

export function loginRecentlyStarted(storage: Pick<Storage, "getItem">, now: number): boolean {
  try {
    const at = Number(storage.getItem(STARTED_KEY));
    return Number.isFinite(at) && at > 0 && now - at >= 0 && now - at < LOOP_WINDOW_MS;
  } catch {
    return false;
  }
}

export function clearLoginStarted(storage: Pick<Storage, "removeItem">): void {
  try {
    storage.removeItem(STARTED_KEY);
  } catch {
    // nothing kept
  }
}
