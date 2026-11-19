# 04: Transforms, Update now and last Update results

**What to build:** Transform choice (none / accent folding / transliteration marked experimental, shown only when compiled in (deferred, see `.scratch/local-index-core/issues/08`) / custom ID from those compiled in) with a "needs a full Update" notice; "Update now" per Database emitting a start-Update command and rendering progress; last Update time, Entry count, duration, error count and the per-path error list (stories 17–22).

**Blocked by:** 03; external prerequisite: `.scratch/local-index-core/issues/07` and `10`

**Status:** ready-for-agent

- [ ] Changing the Transform shows the notice; "Update now" emits the command
- [ ] An unknown custom ID is rejected on the field
- [ ] Progress and results events render; per-path errors are listed
