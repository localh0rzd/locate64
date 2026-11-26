# 01: Root Exclusions use gitignore-style patterns

**What to build:** Replace the Root exclusion matcher in core with the ADR-0011 rules. A pattern without `/` matches at any depth, a leading `/` anchors it to the Root, and a trailing `/` matches directories only. `*` still does not cross `/`. Matching ignores case on Windows and macOS and respects case on Linux. Put this in one core compile function, which later tickets reuse for the global list, the Server and Settings validation. The compile function returns a problem that names the bad pattern. The scanner passes whether the child is a directory, which it already knows, so no extra `stat`. Existing tests that relied on bare patterns matching only at the top level switch to `/`.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] `node_modules` excludes `a/b/node_modules` and its contents
- [ ] `/build` excludes `build` at the Root's top level but not `src/build`
- [ ] `target/` excludes a directory named `target` but not a file named `target`
- [ ] An excluded directory leaves no Entry of its own and adds nothing to its parent's Folder size
- [ ] Case folding on Windows/macOS and exact case on Linux, each tested with a `cfg`-gated test
- [ ] An invalid glob is still a `ConfigError` naming the pattern
- [ ] Tested through Update → search on fixture trees
