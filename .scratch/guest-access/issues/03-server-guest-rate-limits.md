# 03: Server: per-address rate limits for the Guest

**What to build:** Per-address limits that apply only to Guest requests. Addresses are keyed as sign-in limiting keys them (an IPv6 /64 is one address, and `X-Forwarded-For` counts only from trusted proxies), with the injectable clock. The limits are:
- `LOCATE64_GUEST_SEARCHES_PER_MINUTE` (default 60; counts new searches, not page fetches)
- `LOCATE64_GUEST_STREAMS` (default 2 open streaming searches)
- `LOCATE64_GUEST_CONTENT_BYTES_PER_MINUTE` (default 256 MiB of previews, thumbnails and downloads)

`0` disables a limit. Over a limit the Server answers 429 with `Retry-After` and code `rate_limited`, and the audit line is written at most once a minute per address. Signed-in Users are never limited by these. See spec stories 13 and 15.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Each limit trips at its threshold, answers 429 with `Retry-After`, and recovers when the clock moves on
- [ ] Two addresses have independent budgets; two addresses in one IPv6 /64 share one
- [ ] A signed-in User is not limited
- [ ] Rate-limit audit lines are throttled to one a minute per address
- [ ] A value of `0` disables that limit
