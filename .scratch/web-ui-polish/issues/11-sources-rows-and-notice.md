# 11: Web app: even Sources rows, and a notice that covers no button

**What to build:** Fix what the hand check of web-ui-redesign/08 (2026-12-14) found.

**Blocked by:** none

**Status:** done

- [x] Sources sidebar, signed in: every Database has the same layout whatever the length of its name. At the moment "Search million locally" and the "⋯" button stand beside or below the name depending on the width that is left (first row: "⋯" at the end of the second line; second row: the checkbox beside the name and "⋯" alone on a third line). One line for the name with "⋯" at its end, one line for "Search … locally"; a long name is shortened with "…" and has its full text as a tooltip
- [x] The notice ("Copied") does not cover the Action bar's buttons at phone width and in a narrow window (seen at 600 px: it hides "Copy link" and "Open in browser" for as long as it shows). It still moves nothing when it comes and goes
- [x] jsdom tests where they can tell; hand check at 375, 600 and 1200 px

## Comments

- 2026-12-14, orchestrator: two rounds, the first reviewed. Hand check passed in a browser, signed in: at 1200, 600 and 375 px (with the Sources sheet) every Database without a local copy has the same two lines at the same height, long names shortened, "⋯" at the end of line one; "Copied" hangs above the Action bar and the status bar and covers no button. With a local copy "Search … locally" keeps line two and "Sync now", the warning and "synced …" follow below it. Not seen on a device: a phone with a safe area (measured by the reviewer with a substituted inset, the fix by a CSS test only).
