# Spec: Server — Users, Access rules and Server search

Status: ready-for-agent

Vocabulary follows CONTEXT.md. Decisions follow design.md §5 and §7, and ADR-0005, ADR-0006, ADR-0007, ADR-0010. Builds on the local indexing and search core (`.scratch/local-index-core/`) and on core Rule-set filtering (`.scratch/folder-size/issues/04`). The search window (`.scratch/search-window/`, issues 06, 07, 09, 14, 15) and Folder size issue 09 consume the API defined here. Exports, Chunks and sync, and content access (thumbnails, previews, downloads) are a later, separate spec.

## Problem Statement

I can index and search my own disks, but my files live on a NAS and a home server, and my family and I search from laptops, a desktop and phones. I don't want every machine to scan the same shares. I want one machine to keep the Indexes up to date and everyone else to search them over the network: from the CLI, the GUI or a browser. Some of us must only see parts of a share (my kids shouldn't browse my work folder), and a restricted person must never learn what is outside their area, not even folder names or sizes. Searches must stay fast on a big Index; when one is slow I want results to start arriving rather than wait in silence. And the server must be easy to run on bare metal or in Docker behind Traefik or Caddy.

## Solution

`locate64 serve` runs a Server that hosts Databases over a versioned JSON API under `/api/v1`, used identically by the CLI, the GUI and the web app.

- **State** lives in SQLite under the data directory: Users, Access rules, Databases, Roots, schedules, Saved searches. It can be seeded declaratively from a TOML file (`--config seed.toml`), and every key has a `LOCATE64_*` environment variable.
- **Users:** the first run creates the Admin. Built-in Users sign in with passwords (argon2id) and get a session cookie (web) or API tokens (CLI, GUI). Optionally, OIDC or a trusted auth header from trusted proxies.
- **Access rules** per Database grant `metadata` or `content` on subtrees, as allow or deny, deny wins. Each User's effective Rule set decides what every request can see. A restricted User sees no Entries, ancestors or totals outside what they are allowed.
- **Server search:** the Server sorts all Hits and returns pages of 1,000 with a total. If evaluating takes longer than a threshold (default 1 s), the response switches to NDJSON Streaming mode: header, batches, trailer. Closing the request cancels it. Results are capped (default 1M) with "1M+, refine your Query".
- **SSE** pushes "Index updated" and Update progress for the Databases a User can see.
- **Scheduler:** the Server runs Updates on per-Database schedules, and the Admin can trigger one.
- **Deployment:** built-in TLS (rustls) with a self-signed certificate and printed fingerprint on first run when none is configured, `--insecure-http` for LAN or proxies, an optional base path, `/healthz`, and proxy-friendly streaming.

## User Stories

### Running the Server

1. As an Admin, I want `locate64 serve` to start a Server from a data directory, so that one command runs everything.
2. As an Admin, I want state kept in SQLite under the data directory, so that backup is copying one folder.
3. As an Admin, I want to seed Users, Access rules, Databases, Roots and schedules from a TOML file, so that my setup is reproducible and version-controlled.
4. As an Admin, I want every setting available as a `LOCATE64_*` environment variable, so that Docker and compose files need no config file.
5. As an Admin, I want seeding to be idempotent (re-running with the same file changes nothing, and entities it defines are updated to match), so that I can apply it on every start.
6. As an Admin, I want a clear startup error for invalid config (bad Root, unknown Transform, invalid rule), so that a typo doesn't start a half-working Server.
7. As an Admin, I want the Server to listen with TLS using my cert/key files, so that clients connect securely.
8. As an Admin without a certificate, I want a self-signed one generated on first run with its fingerprint printed, so that I get TLS without setting up a CA.
9. As an Admin behind a reverse proxy, I want `--insecure-http`, so that TLS terminates at the proxy.
10. As an Admin, I want to host the Server under a base path (e.g. `/locate64`), so that it can share a domain with other apps.
11. As an Admin, I want `/healthz` to report readiness without auth, so that Docker `HEALTHCHECK` and proxies can probe it.
12. As an Admin, I want graceful shutdown that finishes or aborts in-flight requests cleanly and never corrupts an Index, so that restarts are safe.

### First run and the Admin

13. As an Admin, I want the first run to create the Admin account, so that the Server is never left open without an owner.
14. As an Admin, I want to set the Admin's initial password via seed or environment variable, so that automated deployments need no interactive step.
15. As an Admin who didn't set one, I want a one-time setup token printed to the log that lets me choose the Admin password, so that no default password ever exists.
16. As an Admin, I want the Admin to have full rights on every Database regardless of Access rules, so that I can never lock myself out.

### Authentication

17. As a User, I want to sign in with username and password and get a session cookie in the browser, so that the web app just works.
18. As a User, I want to create, name, list and revoke API tokens, so that the CLI and GUI can authenticate without storing my password.
19. As a CLI user, I want `locate64 remote login` to obtain and store an API token for a Server, so that later commands are authenticated.
20. As a User, I want to sign out, ending my session, so that a shared browser is safe.
21. As an Admin, I want passwords stored with argon2id, so that a leaked database doesn't expose passwords.
22. As an Admin, I want repeated failed sign-ins rate-limited, so that passwords can't be brute-forced.
23. As an Admin, I want to enable OIDC sign-in, so that my family can use our existing identity provider.
24. As an Admin behind Authelia or Authentik forward-auth, I want the Server to accept a trusted auth header, so that people sign in once at the proxy.
25. As an Admin, I want the trusted header honoured only from configured trusted proxies, so that nobody can forge it by sending the header directly.
26. As an Admin, I want an OIDC or header User mapped to a locate64 User (created on first sign-in if allowed), so that Access rules apply to them.
27. As a User, I want unauthenticated API requests to get a clear 401, so that clients can prompt me to sign in.

### Users and Access rules

28. As an Admin, I want to create, rename, disable and delete Users, so that I control who can search.
29. As an Admin, I want to grant or withhold access to a whole Database per User, so that some Databases are private.
30. As an Admin, I want Access rules on subtrees of a Database (by Published path), as allow or deny, so that I can share parts of a share.
31. As an Admin, I want each rule to grant a Permission, `metadata` (may see Entries) or `content` (may also fetch thumbnails, previews and file bytes), so that I can let people find files without downloading them.
32. As an Admin, I want deny to win over allow, so that a denied private folder stays hidden even inside an allowed tree.
33. As a restricted User, I want to see my allowed subtree as my top level, with no ancestor directories outside it, so that I learn nothing about the rest of the share.
34. As an Admin, I want a restricted User's Hits, counts, Folder sizes and Hit totals to include only what they may see, so that nothing leaks through numbers (ADR-0007, ADR-0010).
35. As an Admin, I want Users with identical effective rules to share one cached filtered view, so that many Users cost little.
36. As an Admin, I want rule changes to take effect on the next request, so that revoking access is immediate.
37. As an Admin, I want to preview a User's effective Rule set for a Database, so that I can check my rules before relying on them.

### Databases and Sources

38. As an Admin, I want to manage Databases and their Roots (Scan path, Published path, exclusions, options, Transform) through the API, so that the GUI or a future settings page can edit them.
39. As a User, I want to list the Databases I can see, with name, Index version, last Update time, Entry count of my view, Transform and Update state, so that the sidebar can show health and freshness.
40. As a User, I want Databases I have no access to omitted entirely from that list, so that I don't even learn their names.
41. As an Admin, I want to set suggested Remap rules per Database, and Users to read them, so that clients start with sensible defaults (ADR-0006).

### Updates and scheduling

42. As an Admin, I want a schedule per Database (cron-like or interval), so that Indexes stay fresh without my involvement.
43. As an Admin, I want to trigger an Update now, so that I can refresh after a big change.
44. As an Admin, I want at most one Update per Database at a time, with a trigger during a running Update reported rather than queued twice, so that Updates don't pile up.
45. As an Admin, I want a configurable limit on concurrent Updates across Databases, so that the Server doesn't saturate its disks.
46. As an Admin, I want each Database's last Update result (time, Entries, errors, duration) visible, so that I notice a failing schedule.
47. As a User, I want searches to keep working on the previous Index version during an Update, so that Updates never interrupt me.
48. As an Admin, I want a missing Root (e.g. an unmounted share) to fail that Update and keep the previous Index version, so that an outage doesn't empty the Index.

### Server search

49. As a User, I want to send a Query to `/api/v1` and get Hits sorted by the Server, so that clients don't need the Index.
50. As a User, I want Ranked order by default, or a column sort with direction, so that Server search orders Hits like local search.
51. As a User, I want results in pages of 1,000 with a total count, so that clients can show the first page quickly and scroll for more.
52. As a User, I want to fetch later pages of the same result consistently even if an Update finishes meanwhile, or get a clear "result expired, re-run" response, so that pages never mix Index versions.
53. As a User, I want to search several Databases in one request (or all I can see), so that one Query covers the Server.
54. As a User, I want each Hit to carry the same fields as local Hits (Database, Published path, name, type, flags, size or Folder size and Entry count, timestamps, match ranges, Folded-name flag, Ranked-order class), so that clients render Server and local Hits the same way.
55. As a User, I want Published paths only, never Scan paths, in every response, so that container internals never leak (ADR-0006).
56. As a User, I want a malformed Query to return a structured error with the problem and its position, so that clients can show it inline.
57. As a User whose Query takes longer than the threshold, I want the response to switch to NDJSON Streaming mode, so that Hits start arriving instead of an empty wait.
58. As a client author, I want the Streaming response to be a header line (Index versions, sort, mode), batches of Hits, and a trailer with totals and completion state, so that I can sort and count on the client.
59. As a User, I want to cancel a search by closing the request, so that no cancel protocol is needed (ADR-0005).
60. As an Admin, I want a cancelled search to stop consuming CPU on the Server promptly, so that abandoned Queries don't pile up.
61. As an Admin, I want the Streaming threshold configurable (default 1 s), so that I can tune it for my hardware.
62. As a User, I want results capped at a configurable maximum (default 1M) and marked "1M+, refine your Query", so that a Query like `*` can't overwhelm the Server or the client.
63. As a client author, I want an explicit flag saying whether a result is complete (not capped, not cancelled), so that clients know when narrowing locally is safe.
64. As a client author, I want to opt out of Streaming mode (e.g. for simple scripts), so that I always get plain JSON pages.
65. As an Admin behind nginx, Caddy or Traefik, I want streaming responses to send `X-Accel-Buffering: no` and documented proxy settings, so that proxies don't buffer the stream.
66. As an Admin, I want a configurable limit on concurrent searches per User, so that one User can't starve the others.

### Push events

67. As a User, I want an SSE stream of "Index updated" events (Database, new Index version) for Databases I can see, so that clients refresh results promptly.
68. As a User, I want Update progress events (started, progress, finished, failed) for Databases I can see, so that the sidebar can show progress.
69. As a User, I want the SSE stream to resume after a reconnect using `Last-Event-ID` where possible, or to tell me to resync state, so that I don't silently miss an Index update.
70. As a User, I want events for Databases I can't see never sent to me, so that SSE doesn't leak Database names or activity.
71. As an Admin, I want SSE to send periodic keepalives, so that proxies don't close idle streams.

### Account Saved searches

72. As a User, I want to store Saved searches (name, Query, view settings) in my Server account, so that they follow me across clients.
73. As a User, I want to list, update and delete my account Saved searches, so that I can keep them tidy.
74. As a User, I want my Saved searches visible only to me, so that my searches stay private.

### Security and robustness

75. As an Admin, I want cookie-authenticated mutating requests protected against CSRF (SameSite cookies plus a required header), so that other sites can't act as me.
76. As an Admin, I want every request checked against the requesting User's Rule set at the API layer, so that no endpoint can be used to bypass restrictions.
77. As a client author, I want errors in one JSON shape (machine code, Fluent message id with arguments, HTTP status), so that every client can show localized errors.
78. As an Admin, I want an API version in the path (`/api/v1`) and additive-only changes within v1, so that old clients keep working.
79. As an Admin, I want structured logs of sign-ins, rule changes and Updates, so that I can audit what happened.

## Implementation Decisions

- **Crates:** the HTTP API, auth, scheduler and state live in `locate64-server`, linked into the `locate64` binary as `serve`. Matching, ordering, Rule-set filtering and Folder size come from `locate64-core`; the server adds no matching logic.
- **Modules in `locate64-server`** (indicative):
  - **State store:** SQLite schema for Users, credentials, API tokens (stored hashed), sessions, Databases, Roots, Access rules, schedules, Saved searches, suggested Remap rules, and Update history, with migrations. Seeding from TOML/env is an idempotent reconcile into this store.
  - **Auth:** resolves every request to a User from a session cookie, an API token (bearer), OIDC session, or trusted header (only when the peer address is in the trusted-proxy list). Password hashing with argon2id. Login rate limiting per username and per address.
  - **Access:** computes each User's effective Rule set per Database from Access rules (deny wins, whole-Database grants, Admin bypass) and gives it a stable identity (a hash of the normalized rules). It asks the core for the filtered view of an Index version for that Rule set, cached by (Index version, Rule-set identity) with LRU eviction (ADR-0007). This is the same filtered view a later Export will serialize, so Server search and Local search agree.
  - **Search service:** parses the Query with the core parser, evaluates it on each requested Database's filtered view, merges and sorts with the core comparator, applies the Hit cap, and returns either paged JSON or NDJSON.
  - **Scheduler / Update runner:** runs core Updates on schedules and on demand, one per Database, with a global concurrency limit; publishes progress and "Index updated" to the event bus. The previous Index version stays loaded until searches holding it finish.
  - **Event bus + SSE endpoint:** in-process pub/sub; the SSE endpoint filters events by the subscriber's visible Databases, assigns event IDs, keeps a short replay buffer for `Last-Event-ID`, and sends keepalives.
- **Paged results:** the first page response contains a result id; later pages are fetched by result id and offset. The Server keeps the sorted result for a short TTL, pinned to the Index versions it was computed on. If it expired or was evicted, the response is a distinct "result expired" error and the client re-runs the Query.
- **Streaming switch:** a search request starts evaluating; if it completes within the threshold, the response is a normal JSON first page. Otherwise the response is NDJSON (`application/x-ndjson`) with a header line, Hit batches as found (unsorted; the client sorts), and a trailer with totals, capped flag and completion. Clients that can't handle NDJSON send an opt-out parameter and always get JSON. Closing the connection cancels evaluation via a cancellation token checked between scan chunks. Streaming responses send `X-Accel-Buffering: no`.
- **Completeness flag:** every result (paged first page and Streaming trailer) states complete / capped / cancelled, which the search window uses for narrowing locally.
- **Hit shape** in the API is the core Hit shape serialized to JSON, with Folder size from the User's filtered view (Folder size issue 09).
- **Endpoints** (indicative, all under the base path and `/api/v1`): session sign-in/out; API tokens CRUD; current User; Users CRUD and Access rules CRUD (Admin); effective Rule set preview (Admin); Databases list (visible) and Databases/Roots/schedules CRUD (Admin); trigger Update (Admin); Update history; suggested Remap rules; search (first page or Stream) and result pages; SSE events; account Saved searches CRUD. Plus `/healthz` outside the API.
- **Errors:** one JSON shape `{code, message_id, args, status}`; Query errors add the position. Message ids are Fluent ids shared with the clients.
- **CSRF:** session cookies are `SameSite=Strict`, `HttpOnly`, `Secure` under TLS; mutating cookie-authenticated requests must carry a custom header. Bearer-token requests are exempt.
- **First run:** if no Admin exists, the Server creates one. If a password is given via seed/env it is used; otherwise a one-time setup token is printed and an endpoint lets the holder set the Admin password once.
- **TLS:** rustls with configured cert/key, else a generated self-signed certificate persisted in the data directory with its SHA-256 fingerprint logged; `--insecure-http` disables TLS. No ACME.
- **Docker defaults** follow design.md §7 (`LOCATE64_TLS=off`, trusted proxies `172.16.0.0/12`, base path, `PUID`/`PGID`, `/healthz`). Images and compose examples are packaging work tracked separately from this spec's behaviour.
- **Remote CLI:** `locate64 remote login|search` use the same API and the existing CLI output formats; `remote sync` belongs to the Export/sync spec.

## Testing Decisions

- **One seam: `/api/v1` over real HTTP.** Each test starts the Server in-process on an ephemeral port with a temp data directory (fresh SQLite), seeds it (via the same seed reconcile used in production) with Users, Access rules and Databases built from fixture trees, and talks to it with a real HTTP client: sign in or use a token, send requests, assert on status codes, JSON bodies, NDJSON lines and SSE events. Plain HTTP is used in most tests; one test covers TLS with a generated certificate.
- **A good test** checks external behaviour only: requests in, responses and events out. It never reads SQLite tables, the Rule-set cache or the event bus directly. Time-dependent behaviour (Streaming threshold, result TTL, schedules, rate limits, keepalives) is driven by an injectable clock and configurable thresholds (e.g. threshold 0 to force Streaming), never by long sleeps.
- **Rule-set filtering semantics** stay tested at the existing core seam (fixture tree → Export for a Rule set → Query → Hits). Server tests check that every endpoint applies it: search, Hit totals, Folder size, Database list and SSE.
- **Cases to cover through the seam:**
  - first run creates the Admin; setup token works once; seeded password works; seeding twice is idempotent;
  - sign-in, sign-out, session cookie, API tokens create/use/revoke, 401 without auth, rate limiting after repeated failures;
  - trusted header accepted from a trusted proxy address and ignored from any other; OIDC with a stub provider;
  - Access rules: whole-Database grant/withhold, subtree allow, deny inside allow, no ancestors outside the allowed subtree, `metadata` vs `content`, rule changes effective on the next request, Admin bypass, hidden Databases absent from the Database list;
  - search: Ranked order and column sorts match local search for the same fixture; pages of 1,000 with total; result-expired after the TTL or a new Index version; multiple Databases; structured Query errors with position; Published paths only;
  - Streaming: forced by threshold, header / batches / trailer shape, opt-out returns JSON, closing the request stops evaluation (observable through a test hook or a concurrent-search limit freeing up), cap produces "1M+" and the capped flag;
  - SSE: "Index updated" and progress for visible Databases only, `Last-Event-ID` replay, keepalives;
  - scheduler: scheduled and manual Updates, one at a time per Database, missing Root keeps the previous Index version, searches during an Update use the old version;
  - Saved searches CRUD is per User and private;
  - CSRF header required for cookie-authenticated mutations, not for bearer tokens;
  - `/healthz` without auth, base path honoured on every route.
- **Prior art:** the core tests (fixture tree → Index → Query → Hits, `.scratch/local-index-core/issues/00`, `.scratch/folder-size/issues/01` and `04`) provide the fixtures; Server tests reuse them and add HTTP on top. The repo has no code yet.

## Out of Scope

- Exports, Chunks, Chunk lists, Chunk garbage collection, Export size, and client sync (`locate64 remote sync`, OPFS) — the Export/sync spec.
- Content access: thumbnails, previews, downloads, range requests and the thumbnail cache — a content-access spec. This spec only stores the `content` Permission.
- The web app and GUI screens (search window spec), and any admin/settings UI.
- Docker images, compose examples, release packaging.
- ACME / automatic certificates.
- Native clients' certificate pinning (client side; only the fingerprint is provided here).
- Change-journal based incremental Updates (ADR-0009).

## Further Notes

- The Rule-set view cache is shared with the future Export builder; design its key (Index version + Rule-set identity) so that the Export/sync spec can serialize the same view without recomputing it.
- Open risk carried over: the Export/Rule-set cache can grow with many distinct Rule sets (design.md §8). Expose cache size and evictions in logs or a metrics endpoint from the start.
- HTTP/1.1 aborts cost a new connection (ADR-0005); WAN deployments are expected to use TLS and therefore HTTP/2. Test both protocols at least once.
- The search window's narrowing relies on the completeness flag being exact. Treat "complete" as a guarantee: when in doubt, report incomplete.
