# 01: Core Update reports progress and can be cancelled

**What to build:** `update_with` gets an optional progress sink and a cancel flag (`&AtomicBool`). The scan threads count files, folders, bytes (the sum of file sizes) and errors in shared atomics and sample a recently entered directory. The sink gets an `UpdateProgress` snapshot (`phase`: scanning / building / writing, counts, `recent_dir`, `started`) at most ~4 times per second and at every phase change. The scanner checks the flag between directories. A cancelled Update returns `UpdateError::Cancelled`, writes nothing, leaves no temp debris and releases the lock. See spec stories 6, 7, 9.

**Blocked by:** none

**Status:** done

- [x] Snapshots arrive in phase order with monotonic counts; the last one matches the `UpdateReport`
- [x] Sink calls are throttled (driven by an injectable clock, not sleeps)
- [x] A flag set before or during the scan gives `Cancelled`; the previous Index file is byte-identical and no temp file remains
- [x] `update`/`update_with` without sink and flag behave as before

## Comments

Building cannot be stopped while `build_report` runs, so the cancel flag is checked right after it, before the write.
