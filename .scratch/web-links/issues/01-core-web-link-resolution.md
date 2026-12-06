# 01: Core: `web_link` resolution and the Hit field

**What to build:** A pure function `web_link(published, rules) -> Option<String>` in a new `locate64-core` module `web_link.rs`, with a `WebLinkRule { prefix, url, own: bool }` type and its validation (`prefix` absolute and normalised; `url` absolute `http`/`https` with no query or fragment). Longest prefix on a segment boundary wins; on equal prefixes an own rule wins over the Admin's. The remainder's segments are percent-encoded as `encodeURIComponent` does and joined with a single `/`. `HitJson` and `WireHit` gain an optional `web_link` (skipped when absent), and `Hit` carries it. See spec stories 5 and 14 and "Implementation Decisions".

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Table tests: longest prefix, `/media` not matching `/mediathek`, `/` as a prefix, own over Admin, encoding of space, `#`, `?`, `%`, non-ASCII, URL with and without a trailing slash
- [ ] Validation rejects relative prefixes, non-http(s) URLs, URLs with a query or fragment
- [ ] A `WireHit` without `web_link` still deserializes; `HitJson` omits it when `None`

## Comments
