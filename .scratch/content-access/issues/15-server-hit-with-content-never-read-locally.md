# 15: A Server Hit with `content` is never read locally, in the Preview pane and the Thumbnails view

**What to build:** Make the Preview pane and the Thumbnails view follow content-access/08's rule "Server Hit with `content` → Server thumbnail, never a local read" (08's box; `thumbnails.rs` test `server_hit_with_content_is_never_probed_or_read_locally`). Today both bypass `decide` for Server Hits and run their own order: ask the Server, then fall back to the Remap-matched local file. The fallback runs whenever the Server gives no answer, including when the Server granted `content` but has no thumbnail or preview for the file. In that case, the rule says the Hit keeps its icon or notice.

Where the order lives:
- Preview pane: `preview.rs` `body_of`. A remapped Server Hit falls back to `local(path)` on `NoContentPermission`, `Unavailable` or no connection.
- Thumbnails view: `tile_thumbs.rs` `make_tile`. `server.thumbnail(..)` returning `Ok(None)` falls back to the local file, as does an `Err`. `Ok(None)` currently covers both a refusal (no `content`) and "granted, but no thumbnail".

Separate the Server's two answers:
- **Refused (no `content` Permission):** the Hit follows the local/network rules through its Remap rule. This is 08's "Remapped Server Hit without `content`", and it stays as today.
- **Granted, but nothing to show (e.g. 204):** no local read. The tile keeps its icon, and the pane shows its "no preview" notice.

An unreachable Server is a third case to decide, and recorded under `## Comments`:
- Today a remapped Hit then falls back locally.
- The `content` grant is unknown in that case, so keeping the fallback seems right.

Either route the Server answer through `decide` / the Executor's `Backends::server`, which is a stub returning `None` in `preview.rs` `SystemBackends`, or keep the Preview pane's `ServerContent` call and apply the rule at both call sites. One shared function for both is preferred over two copies.

**Blocked by:** none (content-access/08, /10 and /14 are done)

**Status:** done

- [x] Thumbnails view: a remapped Server Hit whose Server grants `content` but has no thumbnail keeps its icon, and its local file is not read
- [x] Preview pane: the same Hit shows the pane's notice, and its local file is not read
- [x] A remapped Server Hit whose Server refuses (no `content`) still gets a local thumbnail or preview through the 08 policy, as today
- [x] The unreachable-Server case is decided and recorded under `## Comments`, with a test
- [x] Tests with a fake Server transport, for both the pane and the tiles, that count local reads

## Comments

- 2026-12-05, orchestrator: found in content-access/14's second review. The tiles copied the Preview pane's Server-first-then-local order, so the gap is in both. The ticket names that order as "the same backend the Preview pane already uses", so it was not fixed there.

- 2026-12-05, triage (maintainer decisions): an unreachable Server keeps today's local fallback for a remapped Hit (the `content` grant is unknown then). Only the Server's "granted, nothing to show" answer (204 from the thumbnail and preview endpoints) stops the local read; 403 `no_content_permission` keeps the 08 Remap policy. Confirmed in the code: `ServerClient::thumbnail` (`crates/locate64-gui/src/server.rs`) maps every non-200 status to `Ok(None)`, so it has to return the three outcomes separately (e.g. an enum: image, granted-but-none, refused), and the Server answers 204 (`content.rs`) vs 403 (`error.rs` `no_content_permission`). One shared decision function for `preview.rs` `body_of` and `tile_thumbs.rs` `make_tile`.

- 2026-12-05, orchestrator: done, after three review rounds. The Server's answer is classified once, at the HTTP layer:
  - `ThumbnailAnswer`: `Image`, `GrantedNothing`, `Refused`, `Failed(Failure)` or `Unreachable`. `GrantedNothing` covers a 204, an empty 200, or an answer too large to take. `Refused` is a 403 only.
  - `PreviewAnswer`: the same, for the preview endpoint.

  `Asked { Granted, Refused, Unknown }` in `thumbnails.rs` holds the one rule. Only `Granted` (a 204 or content the Server served) stops the local read. A 403, any other status and an unreachable Server keep the 08 Remap fallback, so a remapped Hit's local preview takes precedence over sign-in, rate-limit and file-missing notices. That is the unreachable case decided at triage; it is tested by `a_remapped_hit_whose_server_is_unreachable_reads_its_file_once` in both `tests/preview.rs` and `tests/tile_thumbs.rs`.

  Tiles:
  - They retry, and mark the Server down for the rest of the list, only on an unreachable Server, 401, 429 or 5xx. This holds even when the Remap file supplies the image (`Made::ImageServerDown`).
  - A 404 or 400 is final and never marks the Server down.

  Pane:
  - A refused image thumbnail now takes the Remap fallback; it showed `ImageUnreadable` before.
  - Non-403 failures map through one `failure_notice` helper (401 `SignInAgain`, 429 `RateLimited` with the Server's `Retry-After`, else `Unavailable`).
  - A media thumbnail answer gives its own verdict even after a 200 preview descriptor, so a 403 or 5xx thumbnail on a remapped pdf, audio or video Hit reads it locally.
  - The pane's image cases are guarded by comparing bodies, since the local image read has no counting seam; pdf, audio and video reads are counted.

  Tests:
  - Several new tests fail on 3bce4a4: the 204 tile, refused thumbnail, server-error and Retry-After cases, the transient-failure spawn test and the oversized-answer test.
  - The two 404 tests guard against an earlier draft that treated a 404 as an outage.
  - `cargo test -p locate64-gui` (778 + 75), workspace clippy `-D warnings` and `cargo fmt --check` pass.
