# 17: A Settings save never overwrites an outside edit it has not seen

**What to build:** The desktop config poller reports an outside edit 1 to 2 s late, because it needs two equal polls. A Settings save in that gap replaces the whole file, so the outside edit is lost without the mark the spec asks for. This was already so with Apply; since 08 every committed field writes, so it is easier to hit. Make the write compare first: a write carries the text it was based on, the host compares that with the file right before replacing it, and when they differ it writes nothing and reports the current text. The model takes that as an outside change, puts its own unsaved changes back on top (a field changed on both sides gets 08's conflict mark) and saves again. See spec, Saving Settings.

**Blocked by:** 08

**Status:** done

- [x] Core tests: an outside edit in the gap survives a save of another field; the same field changed on both sides is marked; a save with no outside edit still writes once
- [x] Changes outside the Databases (Server sign-in, sign-out and removal, Global exclusions, theme, limits) are put back on the new file too, not dropped. They edit the document in place today, so they need a form that can be applied again
- [x] Several own writes in flight do not count as outside edits; the first save with no config file works
- [x] An outside change loaded while an own write is pending does not turn the shown value back to the old one

## Comments

- Found in the review of 08 and split off there: it changes every kind of config write, not only the Database edits.
- 2026-12-14, orchestrator: built; three review rounds (17 defects found and fixed), the last one with a fuzzer of 90,000 sequences.
- How it works: `WriteConfig` carries `base`; `replace_user_file_if_unchanged` (`fsutil.rs`) compares it with the file right before the rename; a difference answers `ConfigWriteRefused { current }`. Changes outside the Databases are kept as a `ConfigPatch` (`settings_window/config_patch.rs`, by value and by list element) and put on the new text; Database edits go through 08's merge. At most four refusals in a row, then it counts as a failed write. A missing file with a non-empty base is a failed write too.
- Index deletions run only when no write is in flight, and the host looks at the file once more before it deletes.
- Known limits: a tiny window between compare and rename. If a write already in flight reuses the name of a removed Database, the old Index stays until the next Update. Signing in again to a Server that an outside edit removed within the last 2 s drops the sign-in with the Server; its token stays in the secret store and on the Server. An answer delayed by more than two polls can put back our change after an outside edit undid it.
- Model test: `MODEL_OFFSET=n` starts the seeds elsewhere. It has no arms for Remap rules, signing in again or a missing file; those have plain tests.
