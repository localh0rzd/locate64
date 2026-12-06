# 04: Settings model: "What you can search" and "What guests see"

**What to build:** The read-only category for a User and the Guest: a host command `LoadOwnEffectiveRules` and its answer, rendered as a list of folders (Database, Published path) with "search and open" (`content`) or "names only" (`metadata`), a line saying the Admin sets these, and for the Guest a "Sign in to see more" action. Errors and loading state as in the other Server-backed sections. See spec stories 4, 7.

**Blocked by:** 02, 03

**Status:** done

- [x] Rows and pills follow the Server's answer; nothing is shown for a Database with no visible subtree
- [x] The Guest's variant has the Sign in action; a User's does not

## Comments

- The section is built and tested through the model and the web host, but nothing on the current web page opens the "What you can search" / "What guests see" category yet; 05 (the Settings dialog) makes it reachable.
- Only allowed subtrees are listed. Deny paths inside them (which the Server's answer carries) could later be shown as an "except …" line, to explain why something is missing.
