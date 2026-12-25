# 10: The suggested Remap rules editor takes part in pending

**What to build:** Text typed in a Server Database's suggested Remap rules (admin section, both apps) that has not been saved is **pending** like every other: the footer reads Save, the close question lists it, Save sends it, Discard drops it. Today closing Settings drops it without a question. Found in the reviews of 01 and 06; spec "Saving" has no exception for it.

The model gets an event with which the hosts report the edited list (as `ServerDatabaseFormEdited` does for the form; `None` when it equals the stored list or is cancelled), and `PendingWork` a kind for it. Keep the editor's own Save button (accent of its form).

**Blocked by:** 05, 06

**Status:** ready-for-agent

- [ ] Core tests: typing makes it pending; Save sends it once and closes after the answer; a refusal keeps text and error and the window open; Discard drops it; a Server that goes away
- [ ] The random model knows the event
- [ ] Desktop and web report it, with tests
