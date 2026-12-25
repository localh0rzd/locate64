# 12: The web's Add User and Reset password forms take part in pending

**What to build:** In the web app the name and password typed for a new User, and the password typed for a reset, are local to `AdminUsers.svelte`: the footer reads Close, closing Settings drops them without a question, and so does another category. They are **pending** like every other typed text: the footer reads Save, the close question lists them, Save submits them and closes after the answer, a refusal keeps text, reason and window, Discard drops them. The desktop uses dialogs of its own for both and is not affected.

A typed password stays in memory only as long as its form: it goes when the form is submitted with success, cancelled or discarded, when the User or the sign-in goes, and never appears in the close question, a log or `Debug` output.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Core tests for both forms: pending, Save, refusal, Discard, the User gone, certificate change, several Servers; the password is in no `Debug` output
- [ ] The random model knows the events
- [ ] The web reports them, with tests; both forms keep their text while another category is shown
