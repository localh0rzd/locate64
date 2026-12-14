# 01: Spacing and type tokens, applied everywhere

**What to build:** `ui/pal.slint` gains a spacing global (4 / 8 / 12 / 24 px: `xs`, `s`, `m`, `l`) and a type global (Caption 12, Body 14, Body strong 14 semibold, Subtitle 20; Hit list 13). Every `.slint` file uses them instead of raw px for spacing, padding and font sizes; window and page margins are 24, section gaps 24, label-to-control 12, inside a group 8. Fixed sizes of controls (icon sizes, row heights) may stay raw. See spec, Look and layout.

**Blocked by:** none

**Status:** done

- [x] A test (or build-time check) fails on raw px in `spacing`, `padding*` or `font-size` outside `pal.slint`
- [x] Main, Settings, First run, Open with, Confirm, Sign-in link and Folder wizard windows all use the tokens
- [x] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping

## Comments

- Declared exceptions to the 24 px margin: the Settings banner strip (24 px at the sides, 16 px vertical, because it is empty most of the time) and the Main window's dense full-width bands (toolbar, chips row, notice strip, Action bar, status bar), which keep 12 px side margins.
- Close-out (orchestrator): tokens applied and the raw-px check in `tests/design_tokens.rs`; two review rounds. The Add a Server fields now sit inside the Servers section, so typed URL / user name / password are rebuilt when leaving and re-entering the Servers category (model state such as the sign-in error survives). Screenshot hand check still pending.

- 2026-12-13, status check: the code has landed; only the hand check is left. An agent can do it, so the status stays ready-for-agent.

- 2026-12-14, orchestrator: hand check passed (private headless GNOME + Xwayland, light and dark, default and minimum size); what it found is in ticket 18. Done.
