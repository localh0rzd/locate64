# 07: Core: rare config-write races lose or repeat a change

**What to build:** Fix three failures of the random model test (`crates/locate64-core/tests/settings_window_model.rs`). They are older than settings-save and take several refused or failed config writes in a row, mixed with changes from outside (about 1 in 7,000 seeds). At commit "Settings model: five older config-write bugs", with that commit's generator:

- `MODEL_SEED=16565`: "the sign-in state of http://srv1.test in the file". A sign-out's removal of the token is lost. Likely cause: refused writes that were already replaced report the file's current text, which is ignored while a newer write is undecided. When that one fails, `self.disk` is stale and the retry is worked out against old text.
- `MODEL_SEED=16522`: "the global pattern `**/gx12` the user removed is in the file".
- `MODEL_SEED=17111`: "a glob was written twice".

A later change to the generator moves the seeds: replay them at that commit first and reduce each to a named test.

Tried for the first one, and not good enough: reloading the remembered text after the failure (another seed broke), and appending to the unsaved patch (three existing tests broke). The model now remembers the text the host last reported (`told`), which may be what the retry should be planned on.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Each seed reduced to a named test that fails first
- [ ] A sweep of seeds 1 to 20000 has no failure

## Comments

- 2026-12-24: filed by the orchestrator while working on settings-save/01 to 03.
