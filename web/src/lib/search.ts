import { apiUrl } from "./base";
import { JSON_WRITE_HEADERS, errorCode, retryAfterSeconds } from "./http";
import { readNdjson } from "./ndjson";
import type { Hit, ModelEvent, Order } from "./types";

export interface ServerSearch {
  fetch: typeof fetch;
  base: string;
  generation: number;
  source: string;
  query: string;
  order: Order;
  timeZone: string | null;
  signal: AbortSignal;
  /** Receives the model events the search produces. */
  emit: (event: ModelEvent) => void;
  /** The Server answered 401: the session is over. */
  onUnauthorized?: () => void;
  /** Milliseconds, for `SearchTimed`. */
  clock?: () => number;
}

/** The request body of `POST /api/v1/search` for one Database. */
export function searchBody(s: Pick<ServerSearch, "query" | "source" | "order" | "timeZone">): Record<string, unknown> {
  const body: Record<string, unknown> = { query: s.query, databases: [s.source] };
  if (s.timeZone) body.time_zone = s.timeZone;
  if (s.order === "ranked") {
    body.sort = "ranked";
  } else {
    body.sort = s.order.key;
    body.direction = s.order.direction;
  }
  return body;
}

const SEARCH_HEADERS = { ...JSON_WRITE_HEADERS, accept: "application/json, application/x-ndjson" };

/**
 * Runs one Server search to the end and reports it as model events: pages
 * (`ServerPageReceived`, then `ServerSearchFinished`), or a stream
 * (`StreamStarted`, batches, `StreamTrailerReceived`; `StreamCutOff` if it
 * ends without a trailer). An aborted search reports nothing more. A Query
 * the Server cannot parse (400 `invalid_query`) has no Hits; a 429 is
 * `ServerSearchRateLimited` with the `Retry-After` seconds; a 401 is
 * `ServerSearchUnauthorized` and ends the session (`onUnauthorized`), for the
 * Guest as for a User.
 */
export async function runServerSearch(s: ServerSearch): Promise<void> {
  const { generation, source, emit } = s;
  const now = s.clock ?? (() => Date.now());
  const begin = now();
  const finish = () => {
    emit({ SearchTimed: { generation, source, elapsed_ms: Math.max(0, now() - begin) } });
    emit({ ServerSearchFinished: { generation, source } });
  };
  const fail = () => {
    if (!s.signal.aborted) emit({ ServerSearchFailed: { generation, source } });
  };
  const page = (offset: number, body: any) =>
    emit({
      ServerPageReceived: {
        generation,
        source,
        offset,
        hits: (body.hits ?? []) as Hit[],
        total: body.total ?? 0,
        capped: body.capped === true,
      },
    });

  try {
    let response = await s.fetch(apiUrl(s.base, "api/v1/search"), {
      method: "POST",
      headers: SEARCH_HEADERS,
      body: JSON.stringify(searchBody(s)),
      credentials: "same-origin",
      signal: s.signal,
    });
    let offset = 0;
    for (;;) {
      if (response.status === 401) {
        if (!s.signal.aborted) {
          emit({ ServerSearchUnauthorized: { generation, source } });
          s.onUnauthorized?.();
        }
        return;
      }
      // too many searches (`rate_limited`, `too_many_searches`): the model says when to try again
      if (response.status === 429) {
        if (!s.signal.aborted) emit({ ServerSearchRateLimited: { generation, source, retry_after_secs: retryAfterSeconds(response) ?? 1 } });
        return;
      }
      // Only a Query the Server cannot parse has no Hits; any other refusal is a failure.
      if (response.status === 400 && offset === 0 && (await errorCode(response)) === "invalid_query") {
        page(0, { hits: [], total: 0, capped: false });
        return finish();
      }
      if (!response.ok) return fail();
      if (response.headers.get("content-type")?.includes("application/x-ndjson") && response.body) {
        let sawHeader = false;
        let done = false;
        await readNdjson(response.body, (line: any) => {
          if (s.signal.aborted) return false;
          if (line?.type === "header" && !sawHeader) {
            sawHeader = true;
            emit({ StreamStarted: { generation, source } });
          } else if (line?.type === "hits" && sawHeader) {
            emit({ StreamBatchReceived: { generation, source, hits: line.hits ?? [] } });
          } else if (line?.type === "trailer" && sawHeader) {
            done = true;
            emit({ SearchTimed: { generation, source, elapsed_ms: Math.max(0, now() - begin) } });
            emit({
              StreamTrailerReceived: {
                generation,
                source,
                total: line.total ?? 0,
                capped: line.capped === true,
                complete: line.complete === true,
              },
            });
            return false;
          }
          return true;
        });
        if (s.signal.aborted || done) return;
        return sawHeader ? void emit({ StreamCutOff: { generation, source } }) : fail();
      }
      const body: any = await response.json();
      const count = Array.isArray(body.hits) ? body.hits.length : 0;
      page(offset, body);
      offset += count;
      if (typeof body.result_id !== "string" || count === 0 || offset >= (body.total ?? 0)) {
        return finish();
      }
      response = await s.fetch(apiUrl(s.base, `api/v1/search/${encodeURIComponent(body.result_id)}?offset=${offset}`), {
        credentials: "same-origin",
        signal: s.signal,
      });
    }
  } catch {
    fail();
  }
}
