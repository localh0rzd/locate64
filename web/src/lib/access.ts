import { apiUrl } from "./base";

/**
 * Whether Cloudflare Access has ended for this browser. Its edge answers every request without a valid cookie with a redirect
 * to the team's login page; a `fetch` that follows it fails like a Server that is down (a CORS error). A request that does not
 * follow shows the redirect itself (`opaqueredirect`), which a Server that is really down never gives. A failing probe, an abort after 10 s included, is "no".
 */
export async function accessExpired(fetcher: typeof fetch, base: string): Promise<boolean> {
  try {
    const response = await fetcher(apiUrl(base, "api/v1/server-info"), { credentials: "same-origin", redirect: "manual", cache: "no-store", signal: AbortSignal.timeout(10_000) });
    if (response.type === "opaqueredirect") return true;
    // a runtime that follows anyway ends on the login page, on another origin
    return response.redirected && response.url !== "" && new URL(response.url).origin !== new URL(base).origin;
  } catch {
    return false;
  }
}
