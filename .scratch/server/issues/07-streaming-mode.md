# 07: Streaming mode: NDJSON switch, opt-out and cancel on close

**What to build:** Streaming mode (ADR-0005, stories 57–61, 64–66). If evaluating a search exceeds the threshold (configurable, default 1 s; tests set it to 0), the response becomes `application/x-ndjson`: a header line (Index versions, sort, mode), Hit batches as found, and a trailer with totals, capped flag and completion. A request parameter opts out and always gets JSON pages. Closing the connection cancels evaluation via a cancellation token checked between scan chunks. Streaming responses send `X-Accel-Buffering: no`. A configurable per-User limit caps concurrent searches.

**Blocked by:** 06

**Status:** done

- [x] With threshold 0 the response is NDJSON with header, batches and trailer in the documented shape
- [x] The union of streamed Hits equals the paged result for the same Query
- [x] Opt-out returns JSON pages regardless of the threshold
- [x] Closing the request stops evaluation (observable: the per-User concurrency slot frees up promptly)
- [x] A capped stream's trailer carries the capped flag; a cancelled one is never marked complete
- [x] Streaming responses include `X-Accel-Buffering: no`
- [x] Exceeding the per-User concurrent search limit is refused with a clear error

## Comments

Implementation notes (choices the spec left open):

- Opt-out is a body field `"stream": false` (default `true`), next to `sort` and `direction`. With it the JSON first page is always returned.
- Settings: `stream_threshold_ms` / `LOCATE64_STREAM_THRESHOLD_MS` (default 1000, 0 allowed and streams everything that does not opt out; `SearchSettings::stream_threshold`) and `max_concurrent_searches_per_user` / `LOCATE64_MAX_CONCURRENT_SEARCHES_PER_USER` (default 4, at least 1; `SearchSettings::max_concurrent_searches_per_user`).
- Over the limit: `429` with the shared error shape, code `too_many_searches`, `args.limit`, `Retry-After: 1`. Paged searches count too; a slot is held until the evaluation really ends (for a stream: until it is finished or cancelled).
- The switch: the paged evaluation runs first; if it is still running at the threshold it is cancelled (token checked before each scan chunk, after the sort and between runs of 4,096 Hits built, and in the multi-Database merge) and the search restarts as a stream, so the work lost is at most one threshold plus the short wait for the cancelled evaluation to notice. If the paged result finishes in the race with the threshold, it is returned as normal JSON instead. A Query error or unknown Database is always a JSON error, never a stream.
- Shape (documented in `crates/locate64-server/src/stream.rs` and summarised in `docs/design.md`): header `{"type":"header","mode":"stream","sort","direction","index_versions"}`; batches `{"type":"hits","hits":[...]}` (at most 1,000, unsorted, Hit shape as in paged mode); trailer `{"type":"trailer","total","capped","complete","warnings"}`. Warnings come only in the trailer.
- Cancelling: dropping the response body (connection closed) sets the token and closes the channel; the scan stops and no trailer is sent. The trailer has no `cancelled` field (it could never be true); a stream without a trailer is incomplete. The cap is on Hits sent (first `max_hits` found, not the best `max_hits` as in paged mode) because the stream is unsorted.
- Core: `Databases::search_streaming` (batches per scan-chunk window, limit, `StreamOutcome`) and `Databases::search_cancellable`.
- Not done: documented proxy settings beyond the existing design.md line (no deployment docs exist yet); the evaluation is not cancelled at shutdown other than by the connection dropping.
- Streaming cap: a capped stream holds the first `max_hits` found, not the best (noted in `docs/design.md`); per window of chunks no more than the remaining cap (plus one) is built.
- Test hooks `SearchSettings::before_paged_scan` / `before_stream_scan` (hidden) hold an evaluation until its token is set, so the switch and the slot tests do not depend on timing or socket buffers. The race where the paged search finishes just after the threshold has no deterministic test.
- Known gap: no send timeout for an idle client that keeps a stream open without reading; its search holds a permit until it closes.
