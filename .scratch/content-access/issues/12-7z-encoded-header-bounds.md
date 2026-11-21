# 12: Bound the sizes inside an encoded 7z header

**What to build:** `archive_listing` refuses a 7z whose start header is inconsistent or too large, but a 7z with an encoded (compressed) header still lets the library decompress and allocate by the sizes declared in the header's UnpackInfo, which a crafted file can inflate. Parse those sizes (or wrap the decode) and refuse anything above `ArchiveLimits::max_bytes` with `LimitExceeded`, before `Archive::read` allocates.

**Blocked by:** 03

**Status:** needs-triage

- [ ] A crafted 7z with a small encoded header declaring a huge unpack size returns `LimitExceeded` quickly, without a large allocation
- [ ] Ordinary 7z fixtures (plain and encoded headers) still list correctly
