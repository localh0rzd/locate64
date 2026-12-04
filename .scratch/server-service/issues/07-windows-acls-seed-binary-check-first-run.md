# 07: Windows: ACLs, starter seed file, binary check, first-run token

**What to build:** Bring the Windows backend to parity with Linux.

**Moved into 06 (done there, see its Comments):** the ACLs, the starter seed file, the `--bind` refusal and the owner check. What is left for this ticket is the binary readability check, the first-run output and the reinstall report; the rest of this paragraph is kept as the spec of the moved part. Install restricts `%ProgramData%\locate64\` and the seed file to `NT SERVICE\locate64-server`, SYSTEM and Administrators, removing the access inherited from `%ProgramData%` (so Users can't read it). It creates the starter seed file with `bind` from `--bind` or the default when there is none, and refuses `--bind` when one exists. It checks that `NT SERVICE\locate64-server` (directly or through Users) can read and execute the binary, and refuses with the path named otherwise (for example a per-user Scoop install). After starting, it waits for `/healthz` and prints the URL and the setup token from `serve.log`, "the Admin is already set up", or the `serve.log` path to look in, and it prints the last log lines on a timeout. A reinstall reports what changed (stories 8, 12–17, 29–34, 37).

**Blocked by:** 04, 05, 06

**Status:** ready-for-agent

- [ ] (moved to 06; its real-SCM test checks it, not yet run) The real-SCM test checks with `icacls` that the data directory and seed file grant only the Service account, SYSTEM and Administrators, with no inherited Users access
- [ ] The real-SCM test sees the setup token printed by install
- [ ] A binary only the installing user can read is refused (test)
- [x] (done in 06) `--bind` with an existing seed file fails (test)
- [ ] An existing seed file is left byte-for-byte unchanged by a reinstall (test)

## Comments

- From 05: the SCM backend still has the trait defaults `installed_definition() = None`, `definition_text() = None` (so a Windows reinstall reports no changes) and `check_binary = Ok(())` (no readability check). 07 must implement them (the binary check for `NT SERVICE\locate64-server` or Users, and the reinstall report). `--group` is refused on SCM already (`supports_group() = false`).
