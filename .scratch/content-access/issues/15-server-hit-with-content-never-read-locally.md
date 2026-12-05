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

**Status:** ready-for-agent

- [ ] Thumbnails view: a remapped Server Hit whose Server grants `content` but has no thumbnail keeps its icon, and its local file is not read
- [ ] Preview pane: the same Hit shows the pane's notice, and its local file is not read
- [ ] A remapped Server Hit whose Server refuses (no `content`) still gets a local thumbnail or preview through the 08 policy, as today
- [ ] The unreachable-Server case is decided and recorded under `## Comments`, with a test
- [ ] Tests with a fake Server transport, for both the pane and the tiles, that count local reads

## Comments

- 2026-12-05, orchestrator: found in content-access/14's second review. The tiles copied the Preview pane's Server-first-then-local order, so the gap is in both. The ticket names that order as "the same backend the Preview pane already uses", so it was not fixed there.

- 2026-12-05, triage (maintainer decisions): an unreachable Server keeps today's local fallback for a remapped Hit (the `content` grant is unknown then). Only the Server's "granted, nothing to show" answer (204 from the thumbnail and preview endpoints) stops the local read; 403 `no_content_permission` keeps the 08 Remap policy. Confirmed in the code: `ServerClient::thumbnail` (`crates/locate64-gui/src/server.rs`) maps every non-200 status to `Ok(None)`, so it has to return the three outcomes separately (e.g. an enum: image, granted-but-none, refused), and the Server answers 204 (`content.rs`) vs 403 (`error.rs` `no_content_permission`). One shared decision function for `preview.rs` `body_of` and `tile_thumbs.rs` `make_tile`.
