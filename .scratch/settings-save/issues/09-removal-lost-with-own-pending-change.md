# 09: Removing a Database is lost when the refusal holds our own earlier change

**What to build:** A Database is changed (renamed, or a Published path edited) and then removed while the change's write is unanswered. The removal's write is refused with a text that holds our own change plus an edit by another program. Today the merge takes our own change for one made outside, keeps the Database and writes nothing: the removal is lost without a word. It should go through, as it does without our own earlier change.

Cause: `rebase_with` takes `known` from the oldest refused write's `disk_before`, which lacks our own text that has reached the file since. The Database merge has to compare with the newest of our texts the file is known to have held.

An outside change to the very Database being removed still counts as today (the Database stays, or is asked about; keep what the code does).

Found with a temporary probe while working on 08; the random test does not see it, because the view then matches the file.

**Blocked by:** 08

**Status:** done

- [x] Core tests, red first: rename then remove, and Published path edited then removed, each with an outside edit elsewhere in the refusal's text; the removal is written and a confirmed Index deletion happens
- [x] A Database changed outside at the same time is still handled as before
- [x] The random model checks that a confirmed removal is either written or visible to the User as undone
- [x] A sweep of seeds 1–20000 is clean

## Comments

- Known limit, as on master: when another program changes the same Database entry on top of our unconfirmed rename, the entry equals none of our texts, and the window can take it for a new row. Text typed but not written on the old row is then lost. Roots of that entry put in another order by hand can come back twice or in conflict.
- The `apply_elements` rewrite in `config_patch.rs` that travels with this ticket's change belongs to 08.
- The test `a_theme_that_could_not_be_written_to_an_unreadable_file_is_listed_and_discarded` belongs to 02.
- Compared with master over 70,000 random runs of renames, swaps, additions, removals and hand edits: 3347 wrong results on master, 52 with this change (46 of them a row that vanishes; 466 on master).
- When a Database is renamed, a new one gets its old name, and another program then removes the renamed one before our writes are answered, the renamed one comes back (visibly), as on master. The file looks the same as when the renamed Database's entry was edited to equal the new one; the other choice would drop a row without a word.
