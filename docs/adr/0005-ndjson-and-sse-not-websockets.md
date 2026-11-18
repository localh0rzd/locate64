# NDJSON streaming and SSE over plain HTTP, not WebSockets

Slow Server searches switch to NDJSON streaming, and server push uses SSE. Most interaction during a search is handled on the client: sorting, scrolling, and narrowing a complete result. That leaves cancel-and-requery as the only frequent server round trip. Over HTTP/2 (any TLS deployment) that is one aborted stream plus a new request on the same connection, about as cheap as a WebSocket message. Plain HTTP stays proxy-friendly, cacheable and usable from `curl`, and needs no request-ID, cancellation or reconnect protocol of our own.

## Consequences

Over HTTP/1.1 (plain HTTP in the browser) an abort costs a new connection. That's acceptable on a LAN; WAN deployments are expected to use TLS and therefore HTTP/2.
