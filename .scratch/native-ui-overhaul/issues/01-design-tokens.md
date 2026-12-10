# 01: Spacing and type tokens, applied everywhere

**What to build:** `ui/pal.slint` gains a spacing global (4 / 8 / 12 / 24 px: `xs`, `s`, `m`, `l`) and a type global (Caption 12, Body 14, Body strong 14 semibold, Subtitle 20; Hit list 13). Every `.slint` file uses them instead of raw px for spacing, padding and font sizes; window and page margins are 24, section gaps 24, label-to-control 12, inside a group 8. Fixed sizes of controls (icon sizes, row heights) may stay raw. See spec, Look and layout.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] A test (or build-time check) fails on raw px in `spacing`, `padding*` or `font-size` outside `pal.slint`
- [ ] Main, Settings, First run, Open with, Confirm, Sign-in link and Folder wizard windows all use the tokens
- [ ] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping
