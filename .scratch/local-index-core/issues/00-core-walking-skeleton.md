# 00: Core walking skeleton (fixture tree → Index → Query → Hits)

**What to build:** The first code in the repo and the walking skeleton of `../spec.md`. In `locate64-core`, a test can build an Index from an in-memory fixture tree of Entries, load it, run a Query string, and get back Hits. Build only the minimum: an Index with Entry columns in stable path order and positional parent references, and a Query that understands a bare name term (case-insensitive substring of the name) plus `type:` (`file`, `dir`, `link`). A Hit exposes at least Published path, name, type, and `size` for files. This sets the test pattern for everything after it: fixture tree → Index → Query → Hits, with shared fixture helpers that later issues reuse.

**Blocked by:** None (can start immediately)

**Status:** ready-for-agent

- [ ] A test helper builds an Index from an in-memory tree of Entries (files, directories, symlinks with size and mtime), and later issues can reuse it
- [ ] The Index stores Entries in stable path order with positional parent references, and loading it back gives the same Entries
- [ ] A bare term returns the Hits whose name contains it, case-insensitively
- [ ] `type:file`, `type:dir` and `type:link` restrict Hits to that Entry type, alone or with a bare term
- [ ] File Hits expose Published path, name, type and `size` through a public Hit view
- [ ] Tests go only through the core public API (Query in, Hits out) and don't inspect the column layout
