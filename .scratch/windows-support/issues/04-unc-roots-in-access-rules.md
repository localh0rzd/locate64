# 04: Access rules can name a UNC Root

**What to build:** Let Access rules (and Remap rules) name a path under a UNC Root. Since windows-support/01, a Root at `\\host\share` publishes as `//host/share/...`. Publishing works, the Full rule set `allow("/")` covers it, and the Server maps content back through the Root. But `RulePath::new("//host/share")` is refused because of the empty first segment, so no Access rule can name a UNC Root. Found in the review of windows-support/01. Triage there said to "leave for a follow-up if it grows the ticket, but don't break them".

**Blocked by:** windows-support/01

**Status:** needs-triage

Decisions needed at triage: whether a rule path may start with `//` (UNC only, or any doubled leading slash), and whether the host name compares case-insensitively like the drive letter (ADR-0011).

- [ ] An Access rule `//host/share/sub` is accepted and covers `//host/share/sub/...`
- [ ] A rule path with an empty segment elsewhere (`/a//b`) is still refused
- [ ] A Server with a UNC Root serves its content to a non-Admin User through such a rule

## Comments
