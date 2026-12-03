import { describe, expect, it } from "vitest";
import { runServerSearch, searchBody } from "../src/lib/search";
import type { ModelEvent } from "../src/lib/types";

function ndjson(lines: unknown[], opts: { hold?: AbortSignal } = {}): Response {
  const enc = new TextEncoder();
  const stream = new ReadableStream<Uint8Array>({
    start(c) {
      for (const l of lines) c.enqueue(enc.encode(JSON.stringify(l) + "\n"));
      if (!opts.hold) c.close();
      else opts.hold.addEventListener("abort", () => c.error(new DOMException("aborted", "AbortError")));
    },
  });
  return new Response(stream, { headers: { "content-type": "application/x-ndjson" } });
}

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

function run(fetchImpl: typeof fetch, extra: Partial<Parameters<typeof runServerSearch>[0]> = {}) {
  const events: ModelEvent[] = [];
  const done = runServerSearch({
    fetch: fetchImpl,
    base: "https://h.example/locate64/",
    generation: 3,
    source: "media",
    query: "abc",
    order: "ranked",
    timeZone: "Europe/Berlin",
    signal: new AbortController().signal,
    emit: (e) => events.push(e),
    clock: () => 0,
    ...extra,
  });
  return { events, done };
}

const kinds = (events: ModelEvent[]) => events.map((e) => Object.keys(e as object)[0]);

describe("searchBody", () => {
  it("sends the time zone and the sort the model chose", () => {
    expect(searchBody({ query: "q", source: "m", order: "ranked", timeZone: "Asia/Tokyo" })).toEqual({
      query: "q",
      databases: ["m"],
      time_zone: "Asia/Tokyo",
      sort: "ranked",
    });
    expect(searchBody({ query: "q", source: "m", order: { key: "size", direction: "desc" }, timeZone: null })).toEqual({
      query: "q",
      databases: ["m"],
      sort: "size",
      direction: "desc",
    });
  });
});

describe("runServerSearch", () => {
  it("posts below the base and follows the pages of a result", async () => {
    const calls: { url: string; init?: RequestInit }[] = [];
    const fetchImpl = (async (url: string, init?: RequestInit) => {
      calls.push({ url, init });
      return calls.length === 1
        ? json({ result_id: "r1", offset: 0, hits: [{ path: "/a" }], total: 2, capped: false })
        : json({ result_id: "r1", offset: 1, hits: [{ path: "/b" }], total: 2, capped: false });
    }) as unknown as typeof fetch;
    const { events, done } = run(fetchImpl);
    await done;
    expect(calls[0]!.url).toBe("https://h.example/locate64/api/v1/search");
    expect(JSON.parse(calls[0]!.init!.body as string).time_zone).toBe("Europe/Berlin");
    expect((calls[0]!.init!.headers as Record<string, string>)["x-locate64-csrf"]).toBe("1");
    expect(calls[1]!.url).toBe("https://h.example/locate64/api/v1/search/r1?offset=1");
    expect(kinds(events)).toEqual(["ServerPageReceived", "ServerPageReceived", "SearchTimed", "ServerSearchFinished"]);
    expect((events[1] as any).ServerPageReceived).toMatchObject({ offset: 1, total: 2, generation: 3, source: "media" });
  });

  it("turns an NDJSON response into stream events", async () => {
    const fetchImpl = (async () =>
      ndjson([
        { type: "header", mode: "stream" },
        { type: "hits", hits: [{ path: "/a" }] },
        { type: "trailer", total: 1, capped: false, complete: true },
      ])) as unknown as typeof fetch;
    const { events, done } = run(fetchImpl);
    await done;
    expect(kinds(events)).toEqual(["StreamStarted", "StreamBatchReceived", "SearchTimed", "StreamTrailerReceived"]);
    expect((events[3] as any).StreamTrailerReceived).toMatchObject({ total: 1, complete: true });
  });

  it("reports a stream that ends without a trailer as cut off", async () => {
    const fetchImpl = (async () => ndjson([{ type: "header" }, { type: "hits", hits: [] }])) as unknown as typeof fetch;
    const { events, done } = run(fetchImpl);
    await done;
    expect(kinds(events).at(-1)).toBe("StreamCutOff");
  });

  it("closes the request when cancelled and reports nothing more", async () => {
    const controller = new AbortController();
    const fetchImpl = (async (_u: string, init?: RequestInit) =>
      ndjson([{ type: "header" }], { hold: init!.signal as AbortSignal })) as unknown as typeof fetch;
    const { events, done } = run(fetchImpl, { signal: controller.signal });
    await new Promise((r) => setTimeout(r, 20));
    controller.abort();
    await done;
    expect(kinds(events)).toEqual(["StreamStarted"]);
  });

  it("gives a Query the Server cannot parse no Hits, as a finished search", async () => {
    const { events, done } = run((async () => json({ code: "invalid_query" }, 400)) as unknown as typeof fetch);
    await done;
    expect(kinds(events)).toEqual(["ServerPageReceived", "SearchTimed", "ServerSearchFinished"]);
    expect((events[0] as any).ServerPageReceived.total).toBe(0);
  });

  it("fails the search on any other 400, and ends the session on a 401", async () => {
    const other = run((async () => json({ code: "invalid_request" }, 400)) as unknown as typeof fetch);
    await other.done;
    expect(kinds(other.events)).toEqual(["ServerSearchFailed"]);
    let signedOut = 0;
    const unauthorized = run((async () => json({ code: "unauthorized" }, 401)) as unknown as typeof fetch, { onUnauthorized: () => signedOut++ });
    await unauthorized.done;
    expect(signedOut).toBe(1);
    expect(unauthorized.events).toEqual([{ ServerSearchUnauthorized: { generation: 3, source: "media" } }]);
  });

  it("reports a 429 of either code with its Retry-After, rounded up and at least 1 s", async () => {
    const answer = (code: string, retryAfter?: string) =>
      (async () =>
        new Response(JSON.stringify({ code }), { status: 429, headers: retryAfter ? { "retry-after": retryAfter } : {} })) as unknown as typeof fetch;
    for (const [code, header, seconds] of [
      ["rate_limited", "17", 17],
      ["too_many_searches", "1", 1],
      ["rate_limited", "2.2", 3],
      ["rate_limited", undefined, 1],
      ["rate_limited", "soon", 1],
    ] as const) {
      const { events, done } = run(answer(code, header));
      await done;
      expect(events).toEqual([{ ServerSearchRateLimited: { generation: 3, source: "media", retry_after_secs: seconds } }]);
    }
  });

  it("reports an unreachable Server as a failed search", async () => {
    const { events, done } = run((async () => {
      throw new TypeError("network");
    }) as unknown as typeof fetch);
    await done;
    expect(kinds(events)).toEqual(["ServerSearchFailed"]);
  });
});
