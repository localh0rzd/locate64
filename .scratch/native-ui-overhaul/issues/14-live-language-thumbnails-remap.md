# 14: Language, thumbnail settings and Remap rules apply live

**What to build:** The desktop search window follows Settings changes to the language (remove the TODO in `settings.rs`; same callback path as `HistoryLimitChanged`), thumbnail settings, and Remap rules. Remap rules are a bug today: the desktop GUI never sends `SearchWindowEvent::RemapRulesChanged`; send it at startup and on every change (Settings or config file). See spec, Live state.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] GUI tests: a Remap rule applies to Server Hits at startup and after a change; a language change re-renders the search window; a thumbnail setting change takes effect on the next thumbnail
- [ ] Hand check of the language switch
