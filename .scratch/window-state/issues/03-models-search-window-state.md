# 03: Models: the search window's Window state and restoring it

**What to build:** In the search-window model:
- **View.** `window_state: string`: the fragment (01) of the Query, checked Sources, focused Hit, view settings and `viewer_open`, without `cat`. It follows every change.
- **Restoring.** A `WindowStateRestored { state }` event, sent after `Opened`:
  - Sources named in `src` that the viewer can see are checked and all others unchecked. If none is visible the default Sources stay checked and `source_gone` says so; otherwise missing Sources are dropped quietly.
  - The Query is set and run without `EnterPressed`: no History entry (as `follow_hit_link`).
  - The restored view settings win over the `ViewSettingsLoaded` answer to the `LoadViewSettings` the Source toggles cause, and emit no `PersistViewSettings`. A later change by the User persists as today.
  - The focused Hit settles as a followed Hit link's does (`settle_hit_link`): focused, selected, previewed and scrolled into view once it shows; once the search settles without it, nothing is focused and nothing is said (no `hit_link_gone`). Reuse that machinery rather than copying it.
  - `viewer=1` opens the Viewer once the Hit is focused, under 02's rules.
- `web/src/lib/types.ts` mirrors the event and field; the wasm boundary passes them.

See spec stories 1–5, 7–9 and "Restoring (search-window model)".

**Blocked by:** 01, 02

**Status:** ready-for-agent

- [ ] `window_state` follows the Query, Source toggles, focus, view settings and the Viewer; an untouched window gives `""`
- [ ] Restoring checks the named Sources and runs the Query; the History gets no entry
- [ ] Restored view settings survive a later `ViewSettingsLoaded`, and no `PersistViewSettings` is emitted for them
- [ ] The focused Hit is selected and previewed when it arrives; when it never arrives there is no focus and no notice
- [ ] An unknown Source is dropped; with no visible Source the defaults stay and `source_gone` is set
- [ ] `viewer=1` opens the Viewer on a Hit it can show, and not on one it cannot
- [ ] wasm boundary test for `WindowStateRestored` and `window_state`

## Comments
