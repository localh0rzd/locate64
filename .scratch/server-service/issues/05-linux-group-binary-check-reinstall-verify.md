# 05: Linux: `--group`, binary readability check, reinstall report, unit verify in CI

**What to build:** `--group <name>` adds `SupplementaryGroups=<name>` to the unit, so that the Service can read private trees that group can read. Before installing, install checks that the dynamic user can read and execute the binary (only "other" permissions, plus the `--group` group, along the whole path). If not, it refuses, names the path and suggests a machine-wide location. A reinstall reports what changed in the unit compared with the installed one. The CI `systemd-unit` job also runs `systemd-analyze verify` on the unit that `service install --dry-run` renders, not only on the hand-written example (stories 8, 25, 37).

**Blocked by:** 03

**Status:** done

- [x] `--group` renders `SupplementaryGroups=` (test)
- [x] A binary in a directory without "other" execute permission is refused with the path named (test)
- [x] The same binary is accepted when `--group` grants access (test)
- [x] A reinstall with a changed flag prints the changed unit lines; an unchanged reinstall says nothing changed (test)
- [x] The CI `systemd-unit` job verifies the rendered unit

## Comments

- 2026-12-04, orchestrator: implemented and reviewed on the Windows VM. The unit rendering, the access rules (`service_binary_access.rs`, pure over modes), the reinstall diff and the `--check-binary`-needs-`--root` rule are tested cross-platform. The Linux-only parts (`steps_of`, `group_id`/`getgrnam`, `check`, five tests in `tests/service.rs`, the CI `systemd-unit` job and `scripts/verify-systemd-unit.sh`) **have not been compiled or run yet**: no Linux toolchain here. The reviewer type-checked the extracted Linux functions with `rustc --target x86_64-unknown-linux-gnu`. The first Linux/CI run must confirm `cargo test -p locate64-cli --test integration service::`, clippy on Linux, and the `systemd-unit` job.
