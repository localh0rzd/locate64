# 03: SVG thumbnails on Windows

**What to build:** Make the Server's SVG thumbnail renderer work on Windows. Today `crates/locate64-server/src/svg_render.rs` has a `#[cfg(not(unix))]` `render` that always fails, so a Windows Server serves no SVG thumbnails. The cli test `the_binary_renders_an_svg_in_its_hidden_mode` is `#[cfg(unix)]` for the same reason. On unix, the hidden renderer mode is sandboxed with resource limits (source bytes, CPU seconds). Windows needs an equivalent, for example a Job Object with CPU-time and memory limits, or an explicit decision that SVG stays off on Windows.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] A Windows Server renders SVG thumbnails within the same limits as on unix, or the decision to leave them off is recorded (ADR or CONTEXT.md)
- [ ] `the_binary_renders_an_svg_in_its_hidden_mode` runs on Windows, or its cfg points to that decision

## Comments

- 2026-12-04, orchestrator: split out of windows-support/02. The code comments used to cite that ticket, which only covers test fixtures. Related: content-access/05 (SVG and video thumbnails).

- 2026-12-05, triage (maintainer decisions): render SVG on Windows. The hidden renderer process runs in a Job Object created before it starts running code (create suspended, assign, resume, or `CREATE_SUSPENDED` + `AssignProcessToJobObject`), with `JOB_OBJECT_LIMIT_PROCESS_TIME` from the same `cpu_seconds` and `JOB_OBJECT_LIMIT_PROCESS_MEMORY` from the same cap as unix `RLIMIT_AS` (`MAX_ADDRESS_SPACE`), plus `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and `JOB_OBJECT_LIMIT_ACTIVE_PROCESS` = 1 so it can't spawn children. The source-bytes limit is enforced as on unix. Add a test that a renderer over the CPU or memory limit is stopped and yields no thumbnail. `windows-sys` is already a Windows dependency of the Server (content-access/11).
