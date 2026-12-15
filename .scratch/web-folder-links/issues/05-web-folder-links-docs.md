# 05: Web folder links documentation

**What to build:**
- docs/deployment.md, in the "Web links" section: the two actions and their keys, what a folder and a file give, and the prefix-edge rule.
- docs/design.md: the `web_folder_link` Hit field.
- CHANGELOG entry.
- ADR-0016's Consequences already notes the field (added with the spec).

**Blocked by:** 01, 02

**Status:** done

- [x] The copyparty example in docs/deployment.md also shows a file's Web folder link, and a test checks it as it does the Web link

## Comments

- 2026-12-15, done: "Web folder links" at the end of the Web links section in docs/deployment.md, `web_folder_link` in docs/design.md, one CHANGELOG entry for the feature (01-05). The copyparty-example test checks both backticked URLs in the docs (CRLF-safe) and the Server's answer.
