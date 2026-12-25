# 09: Removing a Database is lost when the refusal holds our own earlier change

**What to build:** A Database is changed (renamed, or a Published path edited) and then removed while the change's write is unanswered. The removal's write is refused with a text that holds our own change plus an edit by another program. Today the merge takes our own change for one made outside, keeps the Database and writes nothing: the removal is lost without a word. It should go through, as it does without our own earlier change.

Cause: `rebase_with` takes `known` from the oldest refused write's `disk_before`, which lacks our own text that has reached the file since. The Database merge has to compare with the newest of our texts the file is known to have held.

An outside change to the very Database being removed still counts as today (the Database stays, or is asked about; keep what the code does).

Found with a temporary probe while working on 08; the random test does not see it, because the view then matches the file.

**Blocked by:** 08

**Status:** ready-for-agent

- [ ] Core tests, red first: rename then remove, and Published path edited then removed, each with an outside edit elsewhere in the refusal's text; the removal is written and a confirmed Index deletion happens
- [ ] A Database changed outside at the same time is still handled as before
- [ ] The random model checks that a confirmed removal is either written or visible to the User as undone
- [ ] A sweep of seeds 1–20000 is clean
