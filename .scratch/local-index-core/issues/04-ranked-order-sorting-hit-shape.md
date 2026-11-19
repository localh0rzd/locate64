# 04: Ranked order, column sorts and the full Hit shape

**What to build:** Hits come back in Ranked order by default: exact (whole folded name equals the term) < prefix < substring, ties broken by Published path; with several name terms the best-ranked term decides; glob and regex Hits rank as substring. Callers can instead ask for a stable sort by name, path, size, modified or created, ascending or descending, with Published path as the final tie-breaker. Every Hit exposes the public shape from `../spec.md` ("Hit shape"): Database, Published path, name, type, flags, size (or Folder size and Entry count for directories), mtime, optional btime, match ranges in name and path, and its Ranked-order class. The core API also supports a limit and a count-only mode.

**Blocked by:** 01, 02; external prerequisite: `.scratch/folder-size/issues/01` (Folder size and Entry count on directory Hits)

**Status:** done

- [x] Exact matches precede prefix matches, which precede substring matches; ties are ordered by path
- [x] Glob and regex Hits rank as substring
- [x] Each column sort works in both directions and is stable and deterministic
- [x] Sorting by size mixes folders (by Folder size) and files
- [x] Match ranges in name and path cover exactly the matched text
- [x] Limit returns the first N in the requested order; count-only returns the total without materialising Hits

Note: the matched-via-Folded-name flag and Folded name in the Hit shape are delivered by ticket 07.
