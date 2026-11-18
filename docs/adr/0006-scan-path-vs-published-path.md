# Separate Scan path and Published path; remapping happens on the client

Each Root has a Scan path (what the indexer reads, e.g. `/data/media` inside a container) and a Published path (what users see, e.g. `/mnt/tank/media`). Indexes, Exports and Remap rules use only Published paths. The Server translates back to the Scan path internally when serving content. Remap rules are stored on each client, because only the client knows where it mounted the files. The Server may offer suggested defaults. This way, moving the container or changing its mounts doesn't break any client's Remap rules.
