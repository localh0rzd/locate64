# 01: Windows Published paths, Access rules and the Full rule set

**What to build:** Make Published paths of Roots on Windows work with Access rules and Exports. Found in the review of packaging-deployment/02 (first Windows run of the test suite).

**Blocked by:** none

**Status:** needs-triage

On Windows a default Published path looks like `C:\Users\...\tree/sub/a.mkv`: the scan path is written with backslashes and the rest with `/`, so the separators are mixed (reproduced with the CLI). Two consequences:

- A Server running on Windows builds an Admin's Export from `RuleSet::new().allow("/")` (`crates/locate64-server/src/exports.rs`), and `RulePath::covers` only matches paths under `/`. Every client therefore syncs an empty Export (`entry_count: 0`).
- `RulePath::new` refuses any rule path that does not start with `/` (drive paths such as `C:/x` are refused on purpose, settings-window/14), so Access rules cannot name a Windows Root at all.

Decisions needed at triage: the canonical form of a Windows Published path (forward slashes, drive letter kept? ADR-0006), whether the Full rule set should be "everything" rather than the path `/`, and how a rule path names a drive.

- [ ] A Server on Windows gives an Admin a non-empty sync Export of a Windows Root
- [ ] A default Published path on Windows has one kind of separator
- [ ] Access rules can name a path under a Windows Root
- [ ] The cli `remote` tests ignored on Windows for this ticket run there

## Comments
