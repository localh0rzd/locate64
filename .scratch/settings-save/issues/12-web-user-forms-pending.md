# 12: The web's Add User and Reset password forms take part in pending

**What to build:** In the web app the name and password typed for a new User, and the password typed for a reset, are local to `AdminUsers.svelte`: the footer reads Close, closing Settings drops them without a question, and so does another category. They are **pending** like every other typed text: the footer reads Save, the close question lists them, Save submits them and closes after the answer, a refusal keeps text, reason and window, Discard drops them. The desktop uses dialogs of its own for both and is not affected.

A typed password stays in memory only as long as its form: it goes when the form is submitted with success, cancelled or discarded, when the User or the sign-in goes, and never appears in the close question, a log or `Debug` output.

**Blocked by:** none

**Status:** done

- [x] Core tests for both forms: pending, Save, refusal, Discard, the User gone, certificate change, several Servers; the password is in no `Debug` output
- [x] The random model knows the events
- [x] The web reports them, with tests; both forms keep their text while another category is shown

## Comments

- Opening "Reset password" on another User drops the password typed for the first one without asking, as before.
- A refusal of a form in a category that is not shown (the footer's Save pressed elsewhere) is question 3 of ticket 11.
- The view hands a typed password back to the web as a `Secret`, so the input can be drawn again after another category.
- One call per form and User is open at a time; a newer password asked for with Save or the form's button waits for its answer. It is still sent when the Admin then presses × and chooses "Keep editing": Save was pressed. Nothing on the form says that it waits, and the web's Admin calls have no timeout, so it waits as long as the browser does.
- Add User sent again with another password after the first was accepted ends in "A User with that name exists."; the User has the first password.
