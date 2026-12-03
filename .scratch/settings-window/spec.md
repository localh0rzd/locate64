# Spec: Settings window

Status: ready-for-agent

Vocabulary follows CONTEXT.md. Decisions follow design.md §3, §5 ("Configuration and scheduling", "Users and access"), §6 and §7, and ADR-0001, ADR-0002, ADR-0006, ADR-0008. The search window (`.scratch/search-window/`) excludes the Settings window and reaches it via ⚙ / Tools; this spec defines it. It edits the config keys defined by the local-index-core spec (Databases, Roots, options, Transforms), the export-sync spec (synced Databases), the content-access spec (thumbnail settings) and the packaging-deployment spec (OS-timer schedules), and uses the Server's existing Admin endpoints (`.scratch/server/`).

## Problem Statement

Everything in locate64 is configurable, but only by hand-editing a TOML file or calling a JSON API. To add a disk, exclude `node_modules`, turn on accent folding, connect to my home Server, tell the app that `/mnt/tank/media` is `M:\` on this laptop, or schedule a nightly Update, I have to know the config format and get it right. When I'm the Admin of a Server, adding a family member or restricting them to one folder means crafting HTTP requests. I want one Settings window, in the GUI and in the web app, where I can do all of this with validation that tells me what's wrong before anything breaks, and where my hand-edits to the config file survive.

## Solution

A Settings window, shared in layout between the Slint GUI and the Svelte web app, with native-only and web-only sections marked. Like the search window, all behaviour lives in a UI-agnostic **settings model** in `locate64-core`: it takes events, produces a view state and emits host commands. Slint and Svelte only render.

Sections:

- **Databases** (native): name, Roots (Scan path, Published path, exclusions), options (stay on one filesystem; symlinks are never followed), Transform (none / accent folding / transliteration / custom ID), Update now, last Update result, schedule.
- **Servers** (native): add by URL, sign in, certificate fingerprint check on first use, per-Database sync options, sign out / remove.
- **Remap rules** (native and web): ordered list, add / edit / reorder / delete, import the Server's suggested defaults, a "test a path" box.
- **Appearance and language**: theme (follow OS / light / dark), language (English, German).
- **Thumbnails and previews** (native): per-mount network size limit, slow-link toggle.
- **History**: size limit, clear.
- **Search locally** (web): per-Database toggle and storage used, mirroring the sidebar.
- **Server administration** (Admin only, GUI and web): Users, Access rules with an effective Rule-set preview, Databases / Roots / schedules on the Server, trigger Update, Update history.

Native settings are saved to the TOML config, preserving comments, formatting and unknown keys. Server settings go through `/api/v1`.

## User Stories

### Opening and saving

1. As a user, I want to open Settings from ⚙ / Tools, so that I can find it.
2. As a user, I want Settings to be a separate window (native) or page (web), so that my search stays where it is.
3. As a user, I want changes validated as I type, with the problem shown next to the field, so that I fix mistakes before saving.
4. As a user, I want Apply / Cancel, with Cancel discarding everything since the last Apply, so that I can experiment safely.
5. As a user, I want to be warned when closing with unapplied changes, so that I don't lose them.
6. As a native user, I want my comments, ordering and unknown keys in the config file preserved when Settings saves, so that hand-edits and Settings coexist.
7. As a native user, I want Settings to notice when the config file changed on disk and offer to reload, so that two editors don't overwrite each other.
8. As a native user, I want the config written atomically, so that a crash never leaves a half-written file.
9. As a native user, I want a link that opens the config file in my editor, so that power users can go straight to the source.

### Databases and Roots (native)

10. As a user, I want to add, rename and remove Databases, so that I can organise what I index.
11. As a user, I want to add a Root by picking a folder, so that I don't have to type paths.
12. As a user, I want the Published path to default to the Scan path, so that the common case needs no thought.
13. As a user, I want to set a different Published path, with a short explanation of when to, so that container and NAS setups work (ADR-0006).
14. As a user, I want to add exclusion globs per Root with a few common presets (`**/node_modules`, `**/.git`, caches), so that noise stays out.
15. As a user, I want invalid globs, relative Published paths, duplicate Database names and overlapping Roots in one Database flagged, so that the config is always valid.
16. As a user, I want "stay on one filesystem" (on by default) per Database, with a warning when I turn it off, so that I don't index `/proc` or other mounts by accident. (Symlinks are recorded and never followed; there is no option to follow them.)
17. As a user, I want to choose a Transform (none, accent folding, transliteration, or a custom ID from those compiled in), so that I can match across accents and scripts (ADR-0008).
18. As a user, I want to be told that changing a Transform needs a full Update, with an "Update now" button, so that I know when it takes effect.
19. As a user, I want transliteration marked experimental, so that I know its coverage may be incomplete (design.md §8).
20. As a user, I want "Update now" per Database with progress, so that I can refresh an Index on demand.
21. As a user, I want each Database's last Update time, Entry count, duration and error count shown, so that I can see that indexing works.
22. As a user, I want to see the per-path errors of the last Update, so that I can fix permissions or add exclusions.
23. As a user, I want removing a Database to ask whether to delete its Index file, so that I don't lose data by accident.

### Schedules (native)

24. As a desktop user, I want to schedule Updates (daily at a time, every N hours, or off), so that my Indexes stay fresh.
25. As a desktop user, I want the schedule registered as an OS timer (systemd user timer, Task Scheduler, launchd), so that Updates run even when the GUI is closed.
26. As a desktop user, I want to see whether the OS timer is installed and when it last ran, so that I can trust it.
27. As a desktop user, I want to remove the OS timer from Settings, so that I can turn scheduling off cleanly.

### Servers (native)

28. As a user, I want to add a Server by URL, so that I can search it.
29. As a user, I want to sign in with username and password and have the client store an API token rather than my password, so that my password isn't kept on disk.
30. As a user, I want to sign in through the Server's OIDC provider in my browser, so that I can use single sign-on.
31. As a user, I want the API token stored in the OS keychain where available (Windows Credential Manager, macOS Keychain, Secret Service), so that it isn't in plain text.
32. As a user adding a Server with a self-signed certificate, I want to see its SHA-256 fingerprint and confirm it matches the one the Server printed, so that I'm not tricked by an impostor.
33. As a user, I want that fingerprint pinned on first use, so that later connections are checked against it.
34. As a user, I want a hard stop with a clear warning when a pinned Server presents a different certificate, and an explicit "trust new certificate" action, so that a changed certificate is never accepted silently.
35. As a user, I want a Server with a publicly trusted certificate to need no pinning, so that normal HTTPS just works.
36. As a user, I want to see each Server's Databases with "keep a Synced index", "include Folded names" and "sync automatically" toggles and the Export size, so that I can choose what to sync (export-sync spec).
37. As a user, I want to sign out of or remove a Server, which revokes its token and offers to delete its Synced indexes, so that I can clean up.
38. As a user, I want a connection test that shows reachability, version and my User name, so that I can debug setup.

### Remap rules (native and web)

39. As a user, I want an ordered list of Remap rules, each a Published-path prefix and a local target, so that remote Hits open on my machine (ADR-0006).
40. As a user, I want to reorder rules by drag or keyboard, with "first match wins" stated, so that I control precedence.
41. As a user, I want to import the Server's suggested Remap rules, choosing which to keep, so that I start with sensible defaults.
42. As a user, I want a "test a path" box that shows which rule matches and the resulting path, so that I can check my rules.
43. As a user, I want separators converted automatically when the target looks like a Windows path (`\\host\share`, `X:\`), so that NAS paths map to drive letters.
44. As a native user, I want a warning when a rule's target doesn't exist on this machine, so that I notice typos.
45. As a web user, I want my Remap rules stored in my browser, so that "Copy path" gives a path that works on this computer.

### Appearance, language and History

46. As a user, I want to choose follow OS / light / dark, so that I can override the OS theme.
47. As a user, I want to choose English or German, defaulting to the OS or browser language, so that the app speaks my language.
48. As a user, I want to set how many History entries are kept and clear History, so that I control what's remembered.

### Thumbnails and previews (native)

49. As a GUI user, I want a "slow link" toggle and a per-mount size limit for local thumbnail generation, so that network shares aren't hammered (content-access spec).

### Web: search locally

50. As a web user, I want a list of Databases with "search locally" toggles, their Export sizes and the storage used, so that I can manage downloads in one place.
51. As a web user, I want to see the browser's storage quota and usage, so that I know whether another Database will fit.

### Server administration (Admin)

52. As an Admin, I want to list, create, disable and delete Users, so that I can manage my family's accounts.
53. As an Admin, I want to reset a User's password or generate a one-time sign-in link, so that I can help someone locked out.
54. As an Admin, I want to see and revoke any User's API tokens and sessions, so that I can cut off a lost device.
55. As an Admin, I want to edit Access rules per Database (allow/deny, `metadata`/`content`, subtree, whole Database), so that I can restrict Users.
56. As an Admin, I want to pick subtrees from the Database's own tree rather than type paths, so that rules point at real folders.
57. As an Admin, I want an effective Rule-set preview for a User and Database ("what does Alice see?"), with a small tree, so that I can check rules before applying them.
58. As an Admin, I want "deny wins" explained where rules overlap, so that the result isn't a surprise.
59. As an Admin, I want to manage the Server's Databases, Roots (Scan path and Published path), Transforms and schedules, so that I don't need the seed file for day-to-day changes.
60. As an Admin, I want to be told when a setting is managed by the seed file or an environment variable and will be overwritten on restart, so that I edit it in the right place.
61. As an Admin, I want to trigger an Update and watch its progress, so that I can refresh after big changes.
62. As an Admin, I want Update history with errors per Database, so that I can see failed scans.
63. As an Admin, I want to manage suggested Remap rules per Database, so that clients get good defaults.

### Keyboard and accessibility

64. As a keyboard user, I want every setting reachable with Tab and arrows, and Ctrl+, (Cmd+, on macOS) to open Settings, so that I never need the mouse.

## Implementation Decisions

- **Settings model in `locate64-core`**, a deep module parallel to the search-window model, with the same shape: events in, view state out, side-effect commands out. No I/O. Exposed to the browser through `locate64-wasm`. Platform differences (native/web, Admin or not, keychain available, OS-timer backend available) are inputs, not forks.
- **Events in** (indicative): section selected, field edited, list item added/removed/moved, folder picked (from a host picker), Apply, Cancel, close requested, config reloaded from disk, Server responses (sign-in result, certificate presented, Databases list, Users, Access rules, Rule-set preview, Update progress, Update history), OS-timer status, path-exists results, storage estimate (web; handled by the search-window model, see below).
- **View state out:** sections with their fields, values and per-field validation messages (Fluent ids + args), dirty flag, enabled actions, pending confirmations (delete Index? trust certificate? overwrite external change?), lists in order, "managed by seed/env" markers, progress indicators.
- **Commands out:** write config (with the edited document), read config, open folder picker, open file in editor, check path exists, register/unregister/query OS timer, start Update, Server calls (sign in, OIDC start, revoke token, list Databases, Admin CRUD, Rule-set preview, trigger Update), store/delete secret in keychain, delete Synced index, set persistent storage (web), request storage estimate (web; the search-window model's `EstimateStorage`, see below).
- **Web storage estimate and the "Search locally" list** (ticket 23) live in the search-window model, not in the settings model: the settings model only lists `SearchLocally` as a section (`Platform.local_search`). The page renders the search window's rows, so the toggles, the sync and the storage figures (`EstimateStorage` / `StorageEstimated`, ADR-0002) are the sidebar's own and the two never disagree.
- **Validation** reuses the core Config module (`.scratch/local-index-core/`), so the Settings window, the CLI and Update agree on what is valid. The model runs it on every edit and maps errors to fields.
- **Config round trip:** the model edits a format-preserving TOML document (`toml_edit`), so comments, key order and unknown keys survive. The host writes it atomically (temp file + rename). On "config reloaded from disk" while dirty, the model asks the user whether to reload or overwrite. Config keys are those defined by the specs that own them; this spec adds `[appearance]` (theme, language) and `[history]` (limit).
- **Servers and secrets:** sign-in exchanges the password for an API token via the existing token endpoint; the password is never stored. Tokens go to the OS keychain through a host command; where no keychain exists (headless Linux), they go into a separate `0600` file in the config directory and Settings says so. OIDC uses the system browser with a loopback redirect, then mints an API token.
- **Certificate pinning (TOFU):** the native HTTP client (shared by CLI and GUI) verifies publicly trusted certificates normally. If verification fails and the Server is new, it reports the presented certificate's SHA-256 fingerprint; the model shows it for confirmation and stores the pin in the client config with the Server entry. Later connections to a pinned Server accept only that certificate. A mismatch is a hard error carrying both fingerprints; replacing the pin is an explicit action. `locate64 remote login` follows the same rule on the terminal (prompt, or `--fingerprint` for scripts).
- **OS-timer schedules** are executed through the `locate64 schedule install|remove|status` subcommand defined in the packaging-deployment spec. The model only emits register/unregister/query commands with the schedule.
- **Remap rules** are an ordered list stored client-side (TOML natively, `localStorage` on the web, keyed by Server). The model's "test a path" uses the same remap function the search-window model uses, so Settings and results agree. Separator conversion is applied when the target matches `\\host\share` or `X:\`.
- **Server administration** uses only the Admin endpoints the Server spec already defines (Users, tokens, Access rules, effective Rule-set preview, Databases/Roots/schedules, trigger Update, Update history, suggested Remap rules). The Server's Databases list marks seed/env-managed fields; if that marker isn't in the API yet, it is a small addition to the Databases and Users responses (a `managed_by: seed|env|null` field per setting).
- **Subtree picker** for Access rules browses the Database's tree through the existing search API (`type:dir path:<prefix>`), as the Admin, so no new tree endpoint is required.
- **Web-only:** the web settings page has Remap rules, Appearance/language, History, Search locally, the User's API tokens and account Saved searches (already in the header menu), and Server administration for the Admin. Databases/Roots, Servers and thumbnail settings are native-only.
- **Localisation:** all labels, help texts and validation messages are Fluent ids in the shared catalogs (English and German).

## Testing Decisions

- **One seam: the settings model's public API in `locate64-core`.** Tests construct the model with a fixture config document and platform inputs, send events, and assert on the view state and emitted commands. Server interactions are scripted fake responses (as in the search-window spec). Config round trips are checked by applying the emitted "write config" document and re-parsing it.
- **A good test** checks external behaviour: events in, view state and commands out, written config text out. It does not inspect internal form state or how validation is wired.
- **Cases to cover:**
  - config round trip preserves comments, ordering and unknown keys; Apply writes, Cancel discards; close with unapplied changes asks; external change while dirty asks;
  - validation for each field type (invalid glob, relative Published path, duplicate Database name, overlapping Roots, unknown Transform ID, malformed Remap target) mapped to the right field, and identical to what the core Config module reports;
  - Published path defaults to the Scan path until edited;
  - Transform change produces the "needs full Update" notice and an Update command on "Update now";
  - schedules emit register/unregister/query commands and render the returned status;
  - Server add: password sign-in → token stored via keychain command, password never in any command or written config; self-signed certificate → fingerprint confirmation → pin written; mismatch → hard error, no requests until "trust new certificate";
  - Remap rules: order changes precedence; "test a path" picks the first match; Windows separator conversion; import of suggested rules lets the user choose;
  - Admin: Users and Access rules CRUD issue the right Server calls; Rule-set preview rendered; seed/env-managed fields are read-only with an explanation; non-Admin never sees the section;
  - web inputs: native-only sections hidden; Remap rules stored via the web storage command; storage estimate shown (by the search-window model's Search locally list).
- **Thin host tests:** the OS keychain backends and the folder picker are not tested automatically; `toml_edit` writes are covered by the model tests.
- **Prior art:** the search-window model tests (`.scratch/search-window/`): fixture inputs → model → events → view state and commands, with scripted Server responses. The repo has no code yet.

## Out of Scope

- The search window itself and its sidebar (search-window spec).
- Implementing OS-timer registration (packaging-deployment spec) and sync, thumbnails or Updates themselves (their own specs).
- Editing the Server's seed file from the UI.
- Self-service sign-up, password reset by email, or multi-factor authentication.
- Group-based Access rules (rules are per User in v1).
- Syncing client settings or Remap rules across devices.
- Full screen-reader support (best effort, as elsewhere).
- End-to-end UI tests for Slint or Svelte.

## Further Notes

- OS keychain storage for API tokens, `toml_edit` round-tripping, and Settings-as-separate-page on the web are decisions made here; design.md only says the GUI edits a TOML config.
- The Admin section is the first admin UI anywhere in locate64; the Server spec explicitly left it out. It uses existing endpoints only, apart from the possible `managed_by` marker.
- Group-based rules would make the Admin section much simpler for families; worth reconsidering after v1.
