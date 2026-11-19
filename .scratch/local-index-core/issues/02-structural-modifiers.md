# 02: Structural modifiers: `path:`, `ext:`, `type:`, `size:`, `modified:`, `created:`

**What to build:** The modifiers that filter on Entry columns rather than names (see `../spec.md`, stories 32–38). `path:` restricts to a subtree or path substring; `ext:` takes one or a comma list of extensions; `type:file|dir|link`; `size:` with `>`, `<`, ranges and units (K/M/G/T, binary multiples) matching files only unless combined with `type:dir` (per the Folder size spec; extend what `.scratch/folder-size/issues/02` built rather than duplicating it); `modified:`/`created:` with dates (`2024`, `2024-03`, `2024-03-15`), ranges and relative values (`7d`, `<2w`). `created:` excludes Entries without a birth time. Bad values are parse errors with positions.

**Blocked by:** 01; external prerequisite: `.scratch/folder-size/issues/02` (`type:dir size:` filters folders by Folder size)

**Status:** ready-for-agent

- [ ] `path:` restricts Hits to the given subtree or path substring
- [ ] `ext:mkv` and `ext:mkv,mp4` match by extension, case-insensitively
- [ ] `type:file`, `type:dir`, `type:link` each return only that type
- [ ] `size:>1G`, `size:<10K`, `size:1M..10M` work with every unit; `size:` alone never returns folders
- [ ] `modified:2024`, `modified:2024-03..2024-06`, `modified:7d`, `modified:<2w` work; relative values are evaluated against an injectable "now" in tests
- [ ] `created:` excludes Entries with no birth time instead of erroring
- [ ] Malformed sizes and dates are parse errors with positions
- [ ] Modifiers combine with negation and `OR`
