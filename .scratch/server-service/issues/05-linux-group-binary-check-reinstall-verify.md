# 05: Linux: `--group`, binary readability check, reinstall report, unit verify in CI

**What to build:** `--group <name>` adds `SupplementaryGroups=<name>` to the unit, so that the Service can read private trees that group can read. Before installing, install checks that the dynamic user can read and execute the binary (only "other" permissions, plus the `--group` group, along the whole path). If not, it refuses, names the path and suggests a machine-wide location. A reinstall reports what changed in the unit compared with the installed one. The CI `systemd-unit` job also runs `systemd-analyze verify` on the unit that `service install --dry-run` renders, not only on the hand-written example (stories 8, 25, 37).

**Blocked by:** 03

**Status:** ready-for-agent

- [ ] `--group` renders `SupplementaryGroups=` (test)
- [ ] A binary in a directory without "other" execute permission is refused with the path named (test)
- [ ] The same binary is accepted when `--group` grants access (test)
- [ ] A reinstall with a changed flag prints the changed unit lines; an unchanged reinstall says nothing changed (test)
- [ ] The CI `systemd-unit` job verifies the rendered unit
