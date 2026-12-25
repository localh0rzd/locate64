# 07: Core: rare config-write races lose or repeat a change

**What to build:** Fix three failures of the random model test (`crates/locate64-core/tests/settings_window_model.rs`). They are older than settings-save and take several refused or failed config writes in a row, mixed with changes from outside (about 1 in 7,000 seeds). At commit "Settings model: five older config-write bugs", with that commit's generator:

- `MODEL_SEED=16565`: "the sign-in state of http://srv1.test in the file". A sign-out's removal of the token is lost. Likely cause: refused writes that were already replaced report the file's current text, which is ignored while a newer write is undecided. When that one fails, `self.disk` is stale and the retry is worked out against old text.
- `MODEL_SEED=16522`: "the global pattern `**/gx12` the user removed is in the file".
- `MODEL_SEED=17111`: "a glob was written twice".

A later change to the generator moves the seeds: replay them at that commit first and reduce each to a named test.

Tried for the first one, and not good enough: reloading the remembered text after the failure (another seed broke), and appending to the unsaved patch (three existing tests broke). The model now remembers the text the host last reported (`told`), which may be what the retry should be planned on.

**Blocked by:** none

**Status:** done

- [x] Each seed reduced to a named test that fails first
- [x] A sweep of seeds 1 to 20000 has no failure

## Comments

- 2026-12-24: filed by the orchestrator while working on settings-save/01 to 03.

## Comments

- 2026-12-25, orchestrator: landed after two review rounds; seeds 1–20004 are clean.
  - 16565 and 16522 had one cause: after a failed write planned on an older text, the retry forgot the changes still owed (`unsaved`), so a removed token or pattern came back when the retry was refused. The retry now carries an owed change if the new text has it and the text the host last reported lacks it (`ConfigPatch::still_owed`).
  - 17111 was a wrong check in the random test: the User typed `**/.git` and also added it with the preset. The check now exempts only that.
  - Left for 08: three rare cases found in review, and the list order.
