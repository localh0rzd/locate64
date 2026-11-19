# 08: Narrowing a complete result locally

**What to build:** When the previous result is complete (not capped, not cancelled) and the new Query provably narrows it (the old Query's terms ANDed with more), the model filters the Hits it holds and emits no Server-search command. Otherwise it requests a new search.

**Blocked by:** 06, 07

**Status:** ready-for-agent

- [ ] Adding an ANDed term to a complete result filters locally with no Server-search command
- [ ] A capped, cancelled or incomplete previous result always triggers a new Server search
- [ ] A Query that widens or changes the result (removed term, new `OR`) triggers a new search
- [ ] Locally narrowed Hits match what a Server search would return for the same fixture
