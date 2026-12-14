# 06: Settings pages: titles, sections, rows and boxed lists

**What to build:** Every Settings page gets a Subtitle page title, Body-strong section headers and `SettingsRow`s (name and muted description left, control right). Lists (Servers, Databases, Roots, Synced indexes, Web links, Global exclusions) become boxed lists: one compact row per item, the primary action visible, the rest in a "⋯" menu. The "Local data directory" and "Open config file" rows move into a fitting page instead of heading every page. See spec, Look and layout, Settings layout.

**Blocked by:** 03, 04, 05

**Status:** done

- [x] `tests/settings*.rs` pass (adapted where only layout changed)
- [x] No page shows more than one button per list row outside the "⋯" menu, except a row's one primary action
- [x] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping

## Comments

Only `crates/locate64-gui/ui/settings.slint` (plus `widgets.slint` and `main.slint` for the shared `Panel`) changed; no model changes, no new tests (layout only). `cargo test -p locate64-gui` passes (1000 + 75); clippy not re-run (no Rust code changed). Reviewed twice; nothing blocking left.

Components: `PageTitle` (Subtitle), `SectionHeader` (Body strong), `SettingsRow` (name + muted description left, control right), `ListRow` (a `Panel` card per item), `Panel` (widgets.slint, one border/radius 8px shared with main.slint's `FormPanel`), `MoreButton` (a Button "\u{22EF}", `about` names the row in its accessible label) in a `MoreSlot` (36x32 px); the `ContextMenuArea` + `Menu` sit beside it at each use (Slint takes the Menu only as a direct child of the area), `CardLine` (see Databases).

Page title: one title, the selected category's label, with ": <note>" when the category has a note (names a Server category); the repeater sits in a zero-spacing layout so it adds no blank space.

General page: Appearance (Theme, Language), "Files" (Local data directory, Config file: moved here from the top of every page), History, Thumbnails are SettingsRows. Schedule is two SettingsRows (Repeat with the status as description; Time of day / Hours between Updates with the field, Set, and "Remove the timer" in the menu). Public URL is a SettingsRow. The slow-link checkbox is a SettingsRow.

Menus ("\u{22EF}") and the one visible action: Servers (own): Test, Sign out, Remove in the menu; visible: "Trust new certificate" when the certificate changed (a guest's "Sign in" then moves into the menu), else a guest's "Sign in". Scan path: Browse visible, Remove Root in the menu. Database tools: "Add Root\u{2026}" visible; "Add Root (type the path)" and "Remove Database" in the menu. Root exclusions: Add exclusion visible, presets in the menu. Update controls: the one button follows the state (Stop while an Update runs, else Update now). Global exclusions: Add visible, "Add common development folders" and "Update all now" in the menu. Server administration: "Add a folder\u{2026}" visible, Refresh in the menu; Database row Edit visible, Delete in the menu. Users: Reset password, Disable/Enable, Delete only in the menu. Tokens: user row Open visible, "Sign-in link" in the menu. Access rules: Edit visible, Delete in the menu. Folder picker: "Use this folder" visible, Up and Close in the menu.

Boxed: Servers, Synced index Databases, Web link rows, admin Databases and Roots, Users, tokens and sessions, access rules, Global exclusion patterns, network mounts (each a `ListRow`); local Databases: each Database's lines (Name ... Update) drawn as one card by `CardLine` from the flat `lines` list (side borders on every line, top on a Name line, bottom on the last line before the next Name line or the Global exclusions), no model change. Its corners are square (a card made of line slices cannot be rounded); check in the hand check.

Rewording kept: "Keep at most (Queries)" and "Add Root (type the path)": no fluent/i18n string uses them (searched the gui and core sources; the labels carry `TODO(fluent)` and are literals).

Left as plain fields, not SettingsRows (they are form fields of a Database card or of an add/edit form, not stand-alone settings): the Database fields (Name, Scan path, Published path, Transform, Exclude), the admin Database editor, the Access rule form's combos and "User"/"Database" filter combos (filters), the Add a Server form, the Web link add row. Skipped (other tickets): inline confirmation prompts, Apply/Cancel (07), per-User "Sessions and tokens" dialog.

Hand check to do: light/dark, default and minimum size of Settings; CardLine and ListRow sizing (a Rectangle holding a layout plus border rectangles), MoreSlot in wrapped rows, the Schedule rows at 640 px width.

Open minor points from the second review (for the hand check or a later pass): the Databases page opens with the "Databases" header directly over the "Global exclusions" header; `external-error` is drawn above the page title; the Users server header is not bold like the other server headers; the Update now/Stop swap drops keyboard focus after the press; the repeated `width/height: parent.*` on every `MoreButton` could move into `MoreSlot`; the guest "Sign in" body is duplicated between Button and MenuItem.

- 2026-12-13, status check: the code has landed; only the hand check is left. An agent can do it, so the status stays ready-for-agent.

- 2026-12-14, orchestrator: hand check passed (private headless GNOME + Xwayland, light and dark, default and minimum size); what it found is in ticket 18. The open minor points above stay as they are. Done.
