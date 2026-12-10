# Spec: Web UI polish: live Server state, Hit links, Public URL, busy feedback

Status: ready-for-agent

Vocabulary follows CONTEXT.md (**Hit link** and **Public URL** were added for this spec). The Public URL decision is ADR 0017. Settled in a grilling session on 2026-12-09.

## Problem Statement

1. After adding a folder (a new Database) on the Server, nothing shows in the web UI until a reload. The UI should show the Server's current state at all times.
2. "Copy link" in the context menu and the Preview does nothing.
3. Pressing "Browse…" in Access rules opens the folder picker, and neither Close nor Use ever closes it again.
4. While a Query is being searched, nothing shows that work is going on.

## Findings

- The Server's SSE stream (`/api/v1/events`, ADR 0005) carries only Update events and `resync`; nothing is sent when Databases, Users, Access rules, Web links or settings change.
- Copy link and Copy path use `navigator.clipboard`, which browsers only offer in a secure context (HTTPS or localhost). Over plain `http://<lan-ip>` it is undefined and the copy fails silently. Copy link also copied a `locate64://` link, which needs the desktop handler.
- `SettingsWindowEvent::AccessPickerClosed` clears the picker without going through `access_call`, so (most likely) no new view is emitted. Shared core: the desktop GUI has the same bug.
- The search window model knows `is_searching()`, but `ViewState` does not expose it.

## Decisions

- **Live Server state.** The Server emits a new SSE event `config_changed` (data: which part changed: `databases`, `users`, `access`, `web_links`, `settings`; added with ticket 09: `saved_searches`, sent only to the owner of the account Saved searches) after any change, whoever made it (any tab, another Admin, the CLI, the desktop GUI). Clients refetch only that part. Both the web UI and the desktop GUI follow it. A new Database shows at once in the Sources sidebar and in Settings.
- **Clipboard.** All copies (Copy path, Copy link, the sign-in link dialog) fall back to a hidden-textarea `execCommand("copy")` when `navigator.clipboard` is missing or refuses, and show a short "Copied" (or "Couldn't copy") toast.
- **Hit link.** Copy link copies Hit links, one per line for several Hits: `<origin>/open?db=<Database>&path=<Published path>` (percent-encoded), where origin is the Public URL if set, else the browser's address (web) or the connected Server address (desktop). The web UI no longer copies `locate64://` links. The desktop GUI gains Copy link for Server Hits.
- **Following a Hit link** opens the search window with only that Database checked, a Query that matches exactly that Hit (visible and editable), the Hit selected and its Preview open. Not signed in and the Guest cannot see it → sign-in page, then on to the Hit. Guest can see it → straight there. No Permission, or the Hit is gone → one message, "This Hit no longer exists or you can't see it" (the two cases look the same).
- **Public URL** (ADR 0017). One Server setting, the complete address (nothing appended). Set in Settings → Server (Admin, web and desktop) or with the `public_url` seed key. `oidc_external_url` is still read as an alias (its value plus the base path). Used for Hit links, sign-in links and the single sign-on callback (`oidc_redirect_url` still wins for the callback). Only `http`/`https`, no query or fragment, trailing slash trimmed; `http` is accepted with a warning that links over http can't be copied with one click elsewhere. Hint under the field: "Used in links you copy. Leave empty to use the address in your browser." Clients read it from `GET /api/v1/version` (`public_url`, `null` when unset).
- **Busy feedback.** `ViewState` gains `searching: bool`, true from the keystroke (debounce included) until every checked Source has answered. After ~150 ms of `searching`, the UI dims the current Hits and shows a spinner in the status bar; fast searches never flicker. Web UI and desktop GUI both.

## Added later

- 2026-12-10: ticket 09 (web Admin rights and account Saved searches follow changes live), found while specifying `native-ui-overhaul`, which builds on ticket 04.
