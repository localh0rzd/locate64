# 03: Archive listings in previews

**What to build:** `archive_listing(max_entries)` in the content module for zip, tar, tar.gz, tar.bz2, tar.xz, tar.zst and 7z, without extracting (stories 20–22). Entries carry name, size, mtime and dir flag; a truncated count when over the limit (default 1,000, configurable); typed errors for encrypted, corrupt and unsupported archives. The preview endpoint returns it as an archive descriptor. Bounded by entry, byte and time limits.

**Blocked by:** 02

**Status:** done

- [x] Each format lists its fixture entries correctly
- [x] An archive over the limit returns the first N plus the remaining count
- [x] Encrypted and corrupt fixtures return their typed errors, not a 500
- [x] A crafted archive (huge entry count, deep nesting) stays within the time limit

## Comments

- `.rar` files (extension and `Rar!` magic) are sniffed as archives so that they preview as `archive_unsupported` instead of `binary`.
- The archive descriptor has two additions UI tickets must handle: the reason `archive_limit` (a byte, time or memory limit stopped the listing before any entry; besides `archive_encrypted`, `archive_corrupt`, `archive_unsupported`) and the field `remaining_exact` (false when a limit stopped the count, so `remaining` is only a lower bound and "N more" should read "at least N more").
- Encoded 7z headers are not bounded beyond the start-header check; see issue 12.
- 2026-11-30, triage of 12: the 7z part of "a crafted archive stays within the time limit" does not hold yet. The library also allocates by counts declared in plain headers (coders, property sizes, LZMA dictionary). Issue 12 now covers all of them.
