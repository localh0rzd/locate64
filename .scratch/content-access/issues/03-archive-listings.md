# 03: Archive listings in previews

**What to build:** `archive_listing(max_entries)` in the content module for zip, tar, tar.gz, tar.bz2, tar.xz, tar.zst and 7z, without extracting (stories 20–22). Entries carry name, size, mtime and dir flag; a truncated count when over the limit (default 1,000, configurable); typed errors for encrypted, corrupt and unsupported archives. The preview endpoint returns it as an archive descriptor. Bounded by entry, byte and time limits.

**Blocked by:** 02

**Status:** ready-for-agent

- [ ] Each format lists its fixture entries correctly
- [ ] An archive over the limit returns the first N plus the remaining count
- [ ] Encrypted and corrupt fixtures return their typed errors, not a 500
- [ ] A crafted archive (huge entry count, deep nesting) stays within the time limit
