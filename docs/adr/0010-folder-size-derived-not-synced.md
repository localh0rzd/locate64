# Folder size is a derived column, never stored in an Export or synced

Directories show the total size of the Entries under them. Storing that total in the Index would make every file change dirty the Chunks of all its ancestors, which are scattered across path order (ADR-0004). It would also leak how much a Rule set hides if a shared total were shipped in a filtered Export (ADR-0007). So Folder size is computed wherever an Index or Export is loaded: one O(n) backwards pass over the size column using parent references. It is never part of the Chunk stream. Each client or Rule set therefore only ever sums what it can see.

## Considered Options

- **Store it in the Index and sync it**: rejected for Chunk churn and for leaking hidden content through ancestor totals.
- **Count hard-linked inodes once (like `du`)**: rejected for v1. It needs an inode column for an edge case; we count each link and label the value "indexed size".
