# 07: Web links documentation

**What to build:** README / docs/deployment.md: a "Web links" section with the copyparty example (Server Published path `/media`, copyparty at `https://files.example.net/media`), the seed key, the Admin and own-link rules, the "no link for name-only Hits" rule and that local Hits have none. The API reference lists the three endpoints and the Hit field.

**Blocked by:** 03

**Status:** done

- [x] The copyparty example works as written against a test Server

## Comments

- 2026-12-09: done. "Web links" section in docs/deployment.md; the three endpoints and the `web_link` Hit field in docs/design.md (the API reference). The test `the_documented_copyparty_example_links_a_hit` loads the seed line that docs/deployment.md shows (asserted via `include_str!`) and checks the Hit's address. Deviation from this ticket's wording: name-only Hits *do* get the link; the spec and ADR-0016 dropped the "no link for name-only Hits" rule on 2026-12-06, and the code follows them.
