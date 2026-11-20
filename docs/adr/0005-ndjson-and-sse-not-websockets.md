# NDJSON streaming and SSE over plain HTTP, not WebSockets

Slow Server searches switch to NDJSON streaming, and server push uses SSE. Most interaction during a search is handled on the client: sorting, scrolling, and narrowing a complete result. That leaves cancel-and-requery as the only frequent server round trip. Over HTTP/2 (any TLS deployment) that is one aborted stream plus a new request on the same connection, about as cheap as a WebSocket message. Plain HTTP stays proxy-friendly, cacheable and usable from `curl`, and needs no request-ID, cancellation or reconnect protocol of our own.

## Consequences

Over HTTP/1.1 (plain HTTP in the browser) an abort costs a new connection. That's acceptable on a LAN; WAN deployments are expected to use TLS and therefore HTTP/2.

A stream is unsorted, so when it hits the Hit cap it holds the *first* `max_hits` Hits found, not the best `max_hits` that paged mode returns. A capped search can therefore show different top Hits depending only on whether it beat the streaming threshold. This is accepted: matching paged mode would mean holding every Hit until the end, which defeats streaming. The trailer's `capped: true` / `complete: false` tells clients not to treat the result as complete or narrow it locally.
