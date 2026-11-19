# 07: Streaming mode: NDJSON switch, opt-out and cancel on close

**What to build:** Streaming mode (ADR-0005, stories 57–61, 64–66). If evaluating a search exceeds the threshold (configurable, default 1 s; tests set it to 0), the response becomes `application/x-ndjson`: a header line (Index versions, sort, mode), Hit batches as found, and a trailer with totals, capped flag and completion. A request parameter opts out and always gets JSON pages. Closing the connection cancels evaluation via a cancellation token checked between scan chunks. Streaming responses send `X-Accel-Buffering: no`. A configurable per-User limit caps concurrent searches.

**Blocked by:** 06

**Status:** ready-for-agent

- [ ] With threshold 0 the response is NDJSON with header, batches and trailer in the documented shape
- [ ] The union of streamed Hits equals the paged result for the same Query
- [ ] Opt-out returns JSON pages regardless of the threshold
- [ ] Closing the request stops evaluation (observable: the per-User concurrency slot frees up promptly)
- [ ] A capped stream's trailer carries the capped flag; a cancelled one is never marked complete
- [ ] Streaming responses include `X-Accel-Buffering: no`
- [ ] Exceeding the per-User concurrent search limit is refused with a clear error
