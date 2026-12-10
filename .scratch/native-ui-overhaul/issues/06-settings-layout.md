# 06: Settings pages: titles, sections, rows and boxed lists

**What to build:** Every Settings page gets a Subtitle page title, Body-strong section headers and `SettingsRow`s (name and muted description left, control right). Lists (Servers, Databases, Roots, Synced indexes, Web links, Global exclusions) become boxed lists: one compact row per item, the primary action visible, the rest in a "⋯" menu. The "Local data directory" and "Open config file" rows move into a fitting page instead of heading every page. See spec, Look and layout, Settings layout.

**Blocked by:** 03, 04, 05

**Status:** ready-for-agent

- [ ] `tests/settings*.rs` pass (adapted where only layout changed)
- [ ] No page shows more than one button per list row outside the "⋯" menu, except a row's one primary action
- [ ] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping
