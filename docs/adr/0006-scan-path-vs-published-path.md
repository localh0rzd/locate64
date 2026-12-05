# Separate Scan path and Published path; remapping happens on the client

Each Root has a Scan path (what the indexer reads, e.g. `/data/media` inside a container) and a Published path (what users see, e.g. `/mnt/tank/media`). Indexes, Exports and Remap rules use only Published paths. The Server translates back to the Scan path internally when serving content. Remap rules are stored on each client, because only the client knows where it mounted the files. The Server may offer suggested defaults. This way, moving the container or changing its mounts doesn't break any client's Remap rules.

## Addendum: the form of a Windows Published path

A Published path always starts with `/` and uses `/` as the only separator, so Access rules (`RulePath`), the Full rule set `allow("/")` and Remap rules need no Windows case. A Windows Scan path `C:\Users\x` publishes as `/C:/Users/x`, with a leading `/` before an upper-case drive letter, as in a file URI. A UNC Root `\\host\share` publishes as `//host/share/...`. The drive letter of a rule path from user input (`/c:/x`) is normalised to upper case on Windows; a bare `C:/x` is still not a rule path. The Server maps a Published path back to the Scan path through the Root that covers it (the Root's Scan path joined with the rest of the path), never by parsing the Published path.

For a Root whose Published path is its Scan path (the default), mapping through the covering Root is the same as dropping the leading `/` of the Published path and turning `/` into `\`. A Root published under another path is mapped through its own Scan path, which that rule cannot do. On Windows, paths are compared ignoring ASCII case (ADR-0011): rule paths, Index paths, Root coverage and Remap rules alike, so `/C:/Data` and `/c:/data` are one path.

Two limits of the case fold. It is ASCII-only: NTFS also ignores case for non-ASCII letters, so an Access rule must be typed in the file's own case for those letters. And it applies on Windows only: macOS is left out on purpose, unlike ADR-0011's "Windows and macOS".
