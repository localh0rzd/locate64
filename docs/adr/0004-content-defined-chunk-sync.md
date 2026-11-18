# Delta sync by content-defined chunks, not server-side diffs

Clients sync a Server's Database by fetching only the missing Chunks. Each Export is serialized in stable path order and cut into ~64 KiB Chunks at boundaries chosen by a rolling hash, then addressed by hash. Clients compare the Chunk list of the new Index version with their Chunk store. This keeps the Server free of per-client state, works unchanged for per-Rule-set Exports, makes Chunks immutable and HTTP-cacheable, and lets the same code run natively and in WASM.

## Consequences

The Index layout must be in stable path order, with parent references by position rather than volatile IDs. Otherwise one rename would rewrite every Chunk. Folded names are a separate Chunk stream so clients can skip them.

## Considered Options

- **Server-side change logs (version→version patches)**: smallest transfers, but needs stored history for every Export of every Rule set.
- **rsync-style rolling checksums on demand**: CPU-heavy on the Server and awkward in the browser.
