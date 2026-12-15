import { describe, expect, it } from "vitest";
import { accessExpired } from "../src/lib/access";

const BASE = "https://h.example/locate64/";

/** A Response as a browser builds one: its type, `redirected` and `url` cannot be set through the constructor. */
function answer(parts: { type?: string; redirected?: boolean; url?: string; status?: number }): Response {
  const response = new Response("{}", { status: parts.status ?? 200 });
  for (const [key, value] of Object.entries(parts)) if (key !== "status") Object.defineProperty(response, key, { value });
  return response;
}

describe("accessExpired", () => {
  it("asks without following redirects, with the browser's cookie, and says yes to the redirect itself", async () => {
    let seen: { url: string; init?: RequestInit } | undefined;
    const fetcher = (async (url: string, init?: RequestInit) => ((seen = { url, init }), answer({ type: "opaqueredirect" }))) as unknown as typeof fetch;
    expect(await accessExpired(fetcher, BASE)).toBe(true);
    expect(seen!.url).toBe(`${BASE}api/v1/server-info`);
    expect(seen!.init).toMatchObject({ redirect: "manual", credentials: "same-origin" });
  });

  it("gives up after a time limit, and an abort is no", async () => {
    let signal: AbortSignal | undefined;
    const fetcher = (async (_url: string, init?: RequestInit) => {
      signal = init?.signal ?? undefined;
      throw new DOMException("aborted", "TimeoutError");
    }) as unknown as typeof fetch;
    expect(await accessExpired(fetcher, BASE)).toBe(false);
    expect(signal).toBeInstanceOf(AbortSignal);
  });

  it("says yes to an answer that ended on another origin", async () => {
    const fetcher = (async () => answer({ redirected: true, url: "https://team.cloudflareaccess.com/login" })) as unknown as typeof fetch;
    expect(await accessExpired(fetcher, BASE)).toBe(true);
  });

  it("says no to a Server that answers, even with an error", async () => {
    for (const status of [200, 401, 502]) {
      const fetcher = (async () => answer({ type: "basic", url: `${BASE}api/v1/server-info`, status })) as unknown as typeof fetch;
      expect(await accessExpired(fetcher, BASE)).toBe(false);
    }
  });

  it("says no to a redirect that stays on the Server", async () => {
    const fetcher = (async () => answer({ redirected: true, url: `${BASE}elsewhere` })) as unknown as typeof fetch;
    expect(await accessExpired(fetcher, BASE)).toBe(false);
  });

  it("says no to a Server that cannot be reached", async () => {
    const fetcher = (async () => {
      throw new TypeError("network");
    }) as unknown as typeof fetch;
    expect(await accessExpired(fetcher, BASE)).toBe(false);
  });
});
