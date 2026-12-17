# 03: Models: the search window's Window state and restoring it

**What to build:** In the search-window model:
- **View.** `window_state: string`: the fragment (01) of the Query, checked Sources, focused Hit, view settings and `viewer_open`, without `cat`. It follows every change.
- **Restoring.** A `WindowStateRestored { state }` event, sent after `Opened`:
  - Sources named in `src` that the viewer can see are checked and all others unchecked. If none is visible the default Sources stay checked and `source_gone` says so; otherwise missing Sources are dropped quietly.
  - The Query is set and run without `EnterPressed`: no History entry (as `follow_hit_link`).
  - The restored view settings win over the `ViewSettingsLoaded` answer to the `LoadViewSettings` the Source toggles cause, and emit no `PersistViewSettings`. A later change by the User persists as today.
  - The focused Hit settles as a followed Hit link's does (`settle_hit_link`): focused, selected and scrolled into view once it shows (previewed only if the restored Preview state is open); once the search settles without it, nothing is focused and nothing is said (no `hit_link_gone`). Reuse that machinery rather than copying it.
  - `viewer=1` opens the Viewer once the Hit is focused, under 02's rules.
- `web/src/lib/types.ts` mirrors the event and field; the wasm boundary passes them.

See spec stories 1–5, 7–9 and "Restoring (search-window model)".

**Blocked by:** 01, 02

**Status:** done

- [x] `window_state` follows the Query, Source toggles, focus, view settings and the Viewer; an untouched window gives `""`
- [x] Restoring checks the named Sources and runs the Query; the History gets no entry
- [x] Restored view settings survive a later `ViewSettingsLoaded`, and no `PersistViewSettings` is emitted for them
- [x] The focused Hit is focused and selected when it arrives (shown in the Preview only if the restored Preview state is open); when it never arrives there is no focus and no notice
- [x] An unknown Source is dropped; with no visible Source the defaults stay and `source_gone` is set
- [x] `viewer=1` opens the Viewer on a Hit it can show, and not on one it cannot
- [x] wasm boundary test for `WindowStateRestored` and `window_state`

## Comments

- Decisions (implementer): `window_state` takes "all Sources checked" as the default Sources (left out of `src`); the restored Hit and `viewer=1` stay in `window_state` while they are still awaited, so a reload before the Hit arrives keeps them. The restored Hit reuses `settle_hit_link` and `AwaitedHit::Restored` (no `hit_link_gone`, no `SignInForHitLink`); UPDATED after review: the restored Preview state wins (no session-only Preview opening and no phone sheet toggle; the Hit shows in the Preview only if `preview=1` restored it open). The fragment's view settings (defaults when a key is absent) always replace the shown ones and win over the pending `ViewSettingsLoaded` (`restored_settings`); only a user edit after the restore differs from them and persists. An empty or unparseable Query is not run; no Hit is awaited then. `types.ts` mirrors the `window_state` field; events are not mirrored there (the web app sends them as plain objects).
- Review fixes: restoring schedules no History pause (`history_pause_scheduled` set); a restored Hit is awaited only when its Database is a Source; the Query is set with `replace_query` (a phone keeps its focus); `AwaitedHit { Link, Restored { viewer } }` replaces the two flags; `check_only`, `search_now` and `await_hit` are shared with `follow_hit_link`.
