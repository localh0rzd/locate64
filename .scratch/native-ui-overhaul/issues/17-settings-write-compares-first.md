# 17: A Settings save never overwrites an outside edit it has not seen

**What to build:** The desktop config poller reports an outside edit 1 to 2 s late, because it needs two equal polls. A Settings save in that gap replaces the whole file, so the outside edit is lost without the mark the spec asks for. This was already so with Apply; since 08 every committed field writes, so it is easier to hit. Make the write compare first: a write carries the text it was based on, the host compares that with the file right before replacing it, and when they differ it writes nothing and reports the current text. The model takes that as an outside change, puts its own unsaved changes back on top (a field changed on both sides gets 08's conflict mark) and saves again. See spec, Saving Settings.

**Blocked by:** 08

**Status:** ready-for-agent

- [ ] Core tests: an outside edit in the gap survives a save of another field; the same field changed on both sides is marked; a save with no outside edit still writes once
- [ ] Changes outside the Databases (Server sign-in, sign-out and removal, Global exclusions, theme, limits) are put back on the new file too, not dropped. They edit the document in place today, so they need a form that can be applied again
- [ ] Several own writes in flight do not count as outside edits; the first save with no config file works
- [ ] An outside change loaded while an own write is pending does not turn the shown value back to the old one

## Comments

- Found in the review of 08 and split off there: it changes every kind of config write, not only the Database edits.
