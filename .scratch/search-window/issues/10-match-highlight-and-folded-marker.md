# 10: Match highlighting, Folded-name marker and remapped paths in rows

**What to build:** Each visible row carries highlight ranges for Name and Path, a ≈ marker with the Folded name when the Hit matched only through its Folded name, and the Path as remapped by the client's Remap rules (first match wins, ADR-0006) with the Published path available for a tooltip.

**Blocked by:** 01; external prerequisite: core Transforms / Folded names and Remap rules must exist

**Status:** ready-for-agent

- [ ] Highlight ranges match the Query terms in Name and Path
- [ ] Folded-only matches carry ≈ and the Folded name
- [ ] Path shows the remapped path when a rule matches, with the Published path alongside
- [ ] Unmatched Published paths are shown unchanged
