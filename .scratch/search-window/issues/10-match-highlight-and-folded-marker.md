# 10: Match highlighting, Folded-name marker and remapped paths in rows

**What to build:** Each visible row carries highlight ranges for Name and Path, a ≈ marker with the Folded name when the Hit matched only through its Folded name, and the Path as remapped by the client's Remap rules (first match wins, ADR-0006) with the Published path available for a tooltip.

**Blocked by:** 01; external prerequisite: core Transforms / Folded names and Remap rules must exist

**Status:** done

- [x] Highlight ranges match the Query terms in Name and Path
- [x] Folded-only matches carry ≈ and the Folded name
- [x] Path shows the remapped path when a rule matches, with the Published path alongside
- [x] Unmatched Published paths are shown unchanged

## Comments

- Done at model level. Rows carry `path` (remapped) and `path_ranges` (shifted onto it, clipped where they fell inside the replaced prefix); name ranges, the Published path and the Folded name (≈ marker) are read from `row.hit`. No second matcher: ranges and the folded-only flag come from `Hit`.
- Client Remap rules did not exist: added core `remap` (`RemapRule`, public `remap_path`), segment-boundary prefix match, first match wins, Windows targets (`\\host\share`, `X:\`) get backslash separators. The model takes `RemapRulesChanged { server, rules }`, keyed by normalised Server URL; local Sources are never remapped.
- Server-supplied match ranges are validated in `From<WireHit>` (bounds and char boundaries).
- Not built: storing client Remap rules in the config and editing them (settings-window/10); the host sends none until then. Rendering lands in search-window/16 pass 3.
