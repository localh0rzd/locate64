# 07: `Transform` trait, accent folding and Folded names

**What to build:** Per-Database Transforms (ADR-0008, `../spec.md` "Transform" and "Transform pinning per Index"). A core `Transform` trait with an ICU4X implementation pinned to a specific `icu_experimental` version. The accent-folding preset maps to `und-t-und-latn-d0-ascii`; custom IDs are accepted only if compiled into the build. The Update fills an optional Folded-name column and records the Transform ID in the Index header. Query terms are transformed with the Index's recorded ID (not the current config) and by default match the original or the Folded name; `fold:off` disables that. Hits report whether they matched only through the Folded name and carry it.

**Blocked by:** 03, 05

**Status:** ready-for-agent

- [ ] With accent folding, `cafe` finds `café`, and `café` still finds `café`
- [ ] `fold:off` matches original names only
- [ ] Folded-only Hits carry the flag and the Folded name; other Hits don't
- [ ] A Database without a Transform has no Folded-name column and behaves as before
- [ ] After a config change to a different Transform, searches keep using the Index's recorded Transform until the next Update
- [ ] An unknown or not-compiled-in Transform ID is a config error
