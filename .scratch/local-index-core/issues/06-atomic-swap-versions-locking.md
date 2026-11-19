# 06: Atomic swap, Index versions, locking and failed-Update safety

**What to build:** Make Updates safe (see `../spec.md`, stories 18–22 and "Locking" / "Error policy"). Each Update writes to a temp file and atomically renames it into place; readers already holding the previous Index version keep it. Each Update writes a new opaque Index version into the header. An Update takes an exclusive per-Database lock and a second Update fails fast, or waits when asked to. A missing or unreadable Root, or a failed write, aborts that Database's Update and leaves the previous Index version in place.

**Blocked by:** 05

**Status:** ready-for-agent

- [ ] A reader opened before an Update still sees the old Hits after it; a newly opened reader sees the new ones
- [ ] Two successive Updates produce different Index versions
- [ ] An interrupted Update (simulated failure mid-write) leaves the previous Index usable and no stray temp files after the next run
- [ ] A missing Root fails that Database and keeps its previous Index version
- [ ] A concurrent second Update is refused without wait, and runs after the first with wait
- [ ] Search never takes the lock
- [ ] Querying a Database that has never been updated returns a distinct "no Index" error
