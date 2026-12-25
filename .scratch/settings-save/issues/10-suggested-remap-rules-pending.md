# 10: The suggested Remap rules editor takes part in pending

**What to build:** Text typed in a Server Database's suggested Remap rules (admin section of the web; the desktop does not draw this editor) that has not been saved is **pending** like every other: the footer reads Save, the close question lists it, Save sends it, Discard drops it. Today closing Settings drops it without a question. Found in the reviews of 01 and 06; spec "Saving" has no exception for it.

The model gets an event with which the hosts report the edited list (as `ServerDatabaseFormEdited` does for the form). The host sends the list on every change; the model itself drops a list that is the stored one, unless another is on its way to the Server (typing the old value back is then still pending). `None` means cancelled, never "equals the stored list", and `PendingWork` a kind for it. Keep the editor's own Save button (accent of its form).

**Blocked by:** 05, 06

**Status:** done

- [x] Core tests: typing makes it pending; Save sends it once and closes after the answer; a refusal keeps text and error and the window open; Discard drops it; a Server that goes away
- [x] The random model knows the event
- [x] The web reports it, with tests

## Comments

Accepted when another Admin changes the stored rules under an unsaved edit (rules have no identity, only a prefix and a target):

- Removing a rule beats the other Admin's edit of it.
- Removing `a → 1` also removes their `c → 1` that replaced it: the same target reads as the same rule.
- Swapped rows: the editor's order wins, also with a concurrent addition. Rows stay where they are in the editor and the other Admin's new rules follow, so that nothing being typed moves; a reorder of theirs shows only while nothing is typed.
- A prefix is remapped once: a rule the user changed or added takes the place of another rule with its prefix.
- A problem the Server reports is named by its rule's prefix, not by a row number.

Hand check in Chromium (1200 and 375 px, light and dark, one German) before the rows got ids; not repeated after that. Not checked: Safari, Firefox, a real phone.
