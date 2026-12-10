# 04: Standard widgets instead of custom look-alikes

**What to build:** Replace `PushButton` with `Button`, `IconButton` with `Button` + `icon`, `Check` with `CheckBox`, `Segments`/`Segment` with checkable `Button`s, and any other custom component that a std-widget or built-in element can stand in for. Each custom component that stays (Hit rows, column `Header`, thumbnail grid, `Chip`, Preview pane, `FileIcon`) gets a one-line comment saying why no standard widget does the job. See spec, Look and layout.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] No custom component remains that duplicates a std-widget
- [ ] Keyboard focus and tab order still reach every control
- [ ] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping
