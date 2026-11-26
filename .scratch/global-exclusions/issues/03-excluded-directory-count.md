# 03: Updates report how many directories Exclusions skipped

**What to build:** The scan counts directories skipped by an Exclusion (one counter; files are not counted). `UpdateReport` exposes the count and `locate64 update` prints it next to the Entry count, e.g. "skipped 312 excluded directories".

**Blocked by:** 01

**Status:** done

- [x] `UpdateReport` gives the number of excluded directories for a fixture tree
- [x] Contents under an excluded directory are not counted again
- [x] `locate64 update` prints the count
