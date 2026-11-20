# 08: Narrowing a complete result locally

**What to build:** When the previous result is complete (not capped, not cancelled) and the new Query provably narrows it (the old Query's terms ANDed with more), the model filters the Hits it holds and emits no Server-search command. Otherwise it requests a new search.

**Blocked by:** 06, 07

**Status:** done

- [ ] Adding an ANDed term to a complete result filters locally with no Server-search command
- [ ] A capped, cancelled or incomplete previous result always triggers a new Server search
- [ ] A Query that widens or changes the result (removed term, new `OR`) triggers a new search
- [ ] Locally narrowed Hits match what a Server search would return for the same fixture

## Comments

Done. Narrowing reuses the engine's own evaluator (`search.rs` `Subject` trait, with `HitSubject` for held Hits) from `search_window/narrow.rs`. Scope: only added modifiers narrow locally — `type:`, `size:`, `path:`, `ext:` and absolute `modified:`/`created:`, combined with AND/OR/-/groups. Added name terms, `regex:`, `case:term`, `db:`, `source:` and relative dates go back to the Source: the client has no Transform to match Folded names and would have to recompute rank and highlights, so it can't guarantee the Hits a fresh search returns. Narrowing by name terms on Sources without a Transform could be a follow-up.
