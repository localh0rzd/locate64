# 04: Settings model: "What you can search" and "What guests see"

**What to build:** The read-only category for a User and the Guest: a host command `LoadOwnEffectiveRules` and its answer, rendered as a list of folders (Database, Published path) with "search and open" (`content`) or "names only" (`metadata`), a line saying the Admin sets these, and for the Guest a "Sign in to see more" action. Errors and loading state as in the other Server-backed sections. See spec stories 4, 7.

**Blocked by:** 02, 03

**Status:** ready-for-agent

- [ ] Rows and pills follow the Server's answer; nothing is shown for a Database with no visible subtree
- [ ] The Guest's variant has the Sign in action; a User's does not

## Comments
