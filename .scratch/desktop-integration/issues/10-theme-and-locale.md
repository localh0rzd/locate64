# 10: OS theme and locale detection

**What to build:** `theme()` with live change notifications and `locale()` per OS, forwarded as inputs/events to the search-window and settings models (stories 37–38).

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Fake-platform test: a theme change event reaches the models
- [ ] German OS locale selects German when no override is set; unsupported locales fall back to English
- [ ] Manual checklist: switching OS dark mode updates the running GUI
