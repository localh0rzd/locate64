# 07: Windows: ACLs, starter seed file, binary check, first-run token

**What to build:** Bring the Windows backend to parity with Linux.

**Moved into 06 (done there, see its Comments):** the ACLs, the starter seed file, the `--bind` refusal and the owner check. What is left for this ticket is the binary readability check, the first-run output and the reinstall report; the rest of this paragraph is kept as the spec of the moved part. Install restricts `%ProgramData%\locate64\` and the seed file to `NT SERVICE\locate64-server`, SYSTEM and Administrators, removing the access inherited from `%ProgramData%` (so Users can't read it). It creates the starter seed file with `bind` from `--bind` or the default when there is none, and refuses `--bind` when one exists. It checks that `NT SERVICE\locate64-server` (directly or through Users) can read and execute the binary, and refuses with the path named otherwise (for example a per-user Scoop install). After starting, it waits for `/healthz` and prints the URL and the setup token from `serve.log`, "the Admin is already set up", or the `serve.log` path to look in, and it prints the last log lines on a timeout. A reinstall reports what changed (stories 8, 12–17, 29–34, 37).

**Blocked by:** 04, 05, 06

**Status:** done

- [x] (moved to 06; checked by its real-SCM test) The real-SCM test checks with `icacls` that the data directory and seed file grant only the Service account, SYSTEM and Administrators, with no inherited Users access
- [x] The real-SCM test sees the setup token printed by install
- [x] A binary only the installing user can read is refused (test)
- [x] (done in 06) `--bind` with an existing seed file fails (test)
- [x] An existing seed file is left byte-for-byte unchanged by a reinstall (test)

## Comments

- From 05: the SCM backend still has the trait defaults `installed_definition() = None`, `definition_text() = None` (so a Windows reinstall reports no changes) and `check_binary = Ok(())` (no readability check). 07 must implement them (the binary check for `NT SERVICE\locate64-server` or Users, and the reinstall report). `--group` is refused on SCM already (`supports_group() = false`).
- 2026-12-04, implemented. `Scm` now has `check_binary`, which walks the binary's DACL for the Service token's SIDs and needs read, execute and SYNCHRONIZE. It treats callback denies as denies and refuses on object denies. The reinstall report is a `Registration` read-back covering account, start type, failure actions, preshutdown timeout and image path, and the first-run output reads `serve.log` from the install offset. Two reviews: the fixes are in. Windows: `cargo test -p locate64-cli` (63 unit, 96 integration) and clippy pass.
  - **Left for a human (why the status is ready-for-human):**
    - The env-gated real-SCM test has not been run. It needs an elevated shell: `LOCATE64_TEST_WINDOWS_SERVICE=1`, with `CARGO_TARGET_DIR` outside the user profile (see its doc comment). It covers the setup token, the unchanged seed file on reinstall and the 06 `icacls` check, so those boxes stay open.
    - The `cfg(unix)` edits in `service_cmd.rs` (the `service_log` signature and the "Service definition" wording) were not compiled; they need a Linux or CI run.

- 2026-12-05, orchestrator: the real-SCM test passes elevated on the Windows VM (see 06): the setup token printed by install, the seed file unchanged byte for byte by a reinstall, and the `icacls` check. Still open, so the status stays ready-for-human: the `cfg(unix)` edits in `service_cmd.rs` have not been compiled (needs Linux or CI).

- 2026-12-05, orchestrator (Linux, Ubuntu x86_64): the `cfg(unix)` edits in `service_cmd.rs` compile; `cargo test -p locate64-cli` passes (all `service::` tests) and clippy `-D warnings` is clean. Closed.
