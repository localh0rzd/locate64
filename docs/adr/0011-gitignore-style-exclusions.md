# Exclusions use gitignore-style patterns, with one Global exclusion list per config

Users want to keep folders like `node_modules` and `.git` out of every Database without repeating the same glob on each Root. So each config (the desktop `config.toml`, the Server's state) gets one top-level **Global exclusion** list. It applies to every Root of every Database, on top of the Root's own exclusions. A Root can set `global_exclude = false` to ignore the global list completely, for example a Root that is a backup of projects including their `.git`.

Global and Root exclusions share one syntax, borrowed from gitignore because users already know it:

- a pattern without `/` matches a name at any depth (`node_modules` behaves like `**/node_modules`);
- a leading `/` anchors the pattern to the Root (`/build` matches only at the top);
- a trailing `/` matches directories only (`target/` leaves files named `target` alone);
- otherwise the existing glob rules hold: paths are Root-relative and `/`-separated, and `*` does not cross `/`.

Matching ignores case on Windows and macOS and respects case on Linux, following how each platform's filesystems usually behave. An excluded path produces no Entry, and the scanner does not descend into it. That includes the excluded directory itself, so Folder size never counts content it cannot see (ADR-0010). Changes take effect at the next Update.

This changes what existing Root exclusions mean: a bare `foo` used to match only at the Root's top level and now matches at any depth. There is no migration, because no configs were released with the old meaning.

## Considered Options

- **A built-in default list**: rejected. Hidden defaults would make files under `.git` or `.cache` silently unsearchable. A Settings button adds a visible preset to the config instead.
- **A Database-level list in between**: rejected for the desktop config. It would be a third place to look, with no use case that Root exclusions don't cover. (The Server's existing `LOCATE64_DATABASE_<NAME>_EXCLUDE` env var stays, as a shorthand for "every Root of this Database".)
- **Negation (`!pattern`) to re-include**: rejected. It would bring in gitignore's ordering rules (for example, you cannot re-include something under an excluded parent) for a rare need that the per-Root switch covers.
- **Keep the excluded directory's own Entry and only prune its contents**: rejected. It would show a Folder size of about 0 for directories that are really large.
- **Plain names instead of globs for the global list**: rejected. It would mean two syntaxes side by side. Under the gitignore rules a bare name already works.
