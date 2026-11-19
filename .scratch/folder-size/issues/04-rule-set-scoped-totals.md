# 04: Rule-set views only add up what the viewer can see

**What to build:** When core filters an Index into an Export for a Rule set (ADR-0007) and that Export is loaded, Folder size and Entry count only include Entries the Rule set can see. Totals never reveal the size of hidden content. Build the minimum Rule-set filtering here (allow/deny per subtree, deny wins, no ancestors outside allowed subtrees) if it doesn't exist yet.

**Blocked by:** 01 (Folder size and Entry count on directory Hits)

**Status:** ready-for-agent

- [ ] A directory containing a denied subtree shows only the allowed total and count
- [ ] For a User whose allowed subtree is deep inside a Root, no ancestors outside it appear, and the topmost visible directory shows only the allowed content
- [ ] A restricted and an unrestricted view of the same Index give different totals for the same directory
- [ ] No visible folder's total is larger than the sum of what that view can open
- [ ] Tested through the core API: fixture tree → Index → Export for a Rule set → load → Query → Hits
