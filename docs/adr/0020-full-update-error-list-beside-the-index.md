# The full Error list of an Update is stored beside the Index

An Update can fail on hundreds of thousands of paths, and the user needs all of them to find the folder to fix or exclude. Until now only a few were kept: the GUI kept the first 200 lines of `locate64 update`'s stderr, and the Server recorded 50 per Update in its store. We now store the **Error list** of the last succeeded Update in one file per Database, `<database>.errors.zst` beside the Index. The core writes it inside the Update, right after the Index, so every way of running an Update (CLI, GUI, schedule, Server) leaves the same file. The next succeeded Update replaces it, or removes it if it had no errors; a failed or cancelled one leaves it, like the Index. The Server serves the file's bytes to Admins unchanged, and every client decodes and groups it with the same core code (natively and through wasm).

## Considered Options

- **Keep every line in the GUI's memory or in a file under `/tmp`**: rejected. It costs no SSD writes, but it only covers Updates the GUI started; scheduled and Server Updates would still show five lines.
- **All errors in the Server's store, per Update record**: rejected. A 171k-row JSON column per Update grows the store with every scheduled run, and the local Databases would still need another place.
- **Uncompressed text**: rejected. Error paths share long prefixes and compress about tenfold, and the user wants SSD writes kept low.
- **The Server groups the list and pages the rows**: rejected. The whole file is a few MB compressed, a single download is simpler than a paged tree API, and the grouping then exists once, in core.

## Consequences

- The file is zstd-compressed text: a header with a format version, the Index version and the error count, then one line per error. The `path: message` lines `locate64 update` writes to stderr escape nothing, so the file has its own escaping for `\`, newline, carriage return and `: ` in a message.
- A list that cannot be written does not fail the Update, as the new Index is already in place: the old list is removed and a warning is logged.
- Readers refuse a list of more than 512 MiB of text, so that a few hostile bytes cannot exhaust memory. The writer does not check this limit.
- A crash between writing the Index and the list leaves the previous list beside the new Index. The Index version in its header tells: the desktop's link for a local Database and the Server's history do not take it for the new Index's. `locate64 errors` prints what is stored.
- Only the last succeeded Update's list exists. The Server's history keeps its 50 lines per record and marks the record that matches the stored list by Index version.
- Deleting a Database deletes its Error list; Exports and Syncs do not carry it.
- The full list is Admin-only on a Server: it may name paths outside a User's Access rules.
