# 04: Rule-set views only add up what the viewer can see

**What to build:** When core filters an Index into an Export for a Rule set (ADR-0007) and that Export is loaded, Folder size and Entry count only include Entries the Rule set can see. Totals never reveal the size of hidden content. Build the minimum Rule-set filtering here (allow/deny per subtree, deny wins, no ancestors outside allowed subtrees) if it doesn't exist yet.

**Blocked by:** 01 (Folder size and Entry count on directory Hits)

**Status:** done

- [x] A directory containing a denied subtree shows only the allowed total and count
- [x] For a User whose allowed subtree is deep inside a Root, no ancestors outside it appear, and the topmost visible directory shows only the allowed content
- [x] A restricted and an unrestricted view of the same Index give different totals for the same directory
- [x] No visible folder's total is larger than the sum of what that view can open
- [x] Tested through the core API: fixture tree → Index → Export for a Rule set → load → Query → Hits

## Comments

Implemented in `crates/locate64-core/src/rules.rs`: `RuleSet` (allow/deny with absolute, NFC-normalised `RulePath`s; deny wins), `Index::visible_entries` and `Index::export_for`. Deferred to export-sync: a canonical `RuleSet` key (sorted and deduplicated, `Hash`) so Users with identical rules share one Export (ADR-0007); skipping denied subtrees in path order instead of checking each Entry, for 10M-Entry Exports; the Permission level (`metadata`/`content`).
