# 05: Window sizes: sensible defaults, content-derived minimums, remembered sizes

**What to build:** Every window opens at a default that fits its content (Settings 960×680), capped at 90% of the work area; cannot be made smaller than its layout's minimum; remembers its size (a stored size below the minimum is ignored). Rows that do not fit wrap their buttons onto a second line instead of being clipped sideways; a vertically overflowing page shows a visible scrollbar. Dialogs size to their content. See spec, Look and layout, Window sizes.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] A test for the size rule (default capped to the work area; stored size below the minimum ignored)
- [ ] Settings: every page at minimum size shows all controls, by scrolling vertically only
- [ ] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping
