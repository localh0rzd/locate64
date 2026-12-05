# 01: Windows Published paths, Access rules and the Full rule set

**What to build:** Make Published paths of Roots on Windows work with Access rules and Exports. Found in the review of packaging-deployment/02 (first Windows run of the test suite).

**Blocked by:** none

**Status:** done

On Windows a default Published path looks like `C:\Users\...\tree/sub/a.mkv`: the scan path is written with backslashes and the rest with `/`, so the separators are mixed (reproduced with the CLI). Two consequences:

- A Server running on Windows builds an Admin's Export from `RuleSet::new().allow("/")` (`crates/locate64-server/src/exports.rs`), and `RulePath::covers` only matches paths under `/`. Every client therefore syncs an empty Export (`entry_count: 0`).
- `RulePath::new` refuses any rule path that does not start with `/` (drive paths such as `C:/x` are refused on purpose, settings-window/14), so Access rules cannot name a Windows Root at all.

Decisions needed at triage: the canonical form of a Windows Published path (forward slashes, drive letter kept? ADR-0006), whether the Full rule set should be "everything" rather than the path `/`, and how a rule path names a drive.

- [x] A Server on Windows gives an Admin a non-empty sync Export of a Windows Root
- [x] A default Published path on Windows has one kind of separator, in the form `/C:/Users/x/tree/sub/a.mkv`
- [x] Access rules can name a path under a Windows Root
- [x] The cli `remote` tests ignored on Windows for this ticket run there

## Comments

- 2026-12-05, triage (maintainer decisions): the canonical Windows Published path is forward slashes with a leading `/` before the drive letter, as in file URIs: `C:\Users\x` scans publish as `/C:/Users/x`. Every rule path still starts with `/`, so `RulePath::new`, the Full rule set `allow("/")` (`exports.rs`) and `RulePath::covers` need no new case; `/C:/x` becomes a valid rule path while a bare `C:/x` stays refused (settings-window/14). Also:
- The drive letter is upper-case in the canonical form (`/c:/x` from user input is normalised), and the comparison ignores case on Windows like the rest (ADR-0011).
- The Server maps the Published path back to the Scan path for content (drop the leading `/`, `/` → `\`); UNC Roots (`\\host\share`) publish as `//host/share/...` (leave for a follow-up if it grows the ticket, but don't break them).
- Record the form in ADR-0006 (an addendum) and CONTEXT.md's Published path entry.
- Remap rules on clients match the new form; a Windows client remapping `/C:/...` to its own drive is the same prefix rewrite as today.

- 2026-12-05, orchestrator: done. Canonical form `/C:/...` via `canonical_published_path` (`index.rs`); verbatim `\?\` Scan paths publish like plain ones; on Windows rule, Root, Remap and Access comparisons fold ASCII case (non-ASCII is not folded, macOS is left out: ADR-0006 addendum). The Server's content check `plain_path` accepts a first segment `X:`. Two reviews; no security finding above low. UNC paths in Access rules: windows-support/04.
