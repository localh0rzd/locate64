# 03: NFC + case folding, `case:` and `regex:`

**What to build:** Text matching as in `../spec.md`, "Text matching" and "Normalization". Names are stored NFC-normalized with original casing, and matched against a case-folded copy; Query terms get the same NFC + Unicode case folding. `case:` switches a term (or the whole Query) to NFC-only, case-sensitive comparison. `regex:` matches a regular expression against the name, or against the path when the pattern contains a separator. An invalid regex is a parse error with position.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] An NFD name and an NFC term (and vice versa) match
- [ ] Non-ASCII case folding works (`ÄRGER` finds `ärger`, `straße` vs `STRASSE` per Unicode full folding)
- [ ] Hits display names with their original casing
- [ ] `case:` makes `README` and `readme` distinct
- [ ] `regex:` matches names, and paths when the pattern contains a separator
- [ ] An invalid regex gives an error with position
