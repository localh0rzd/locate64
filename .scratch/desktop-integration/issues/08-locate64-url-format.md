# 08: `locate64://` link format and link decision in core

**What to build:** In `locate64-core`: build and parse `locate64://reveal|open?server=…&db=…&path=…` (percent-encoded UTF-8; anything else rejected), and a pure link-decision function from (parsed link, that Server's Remap rules, existence result, file classification) to reveal / confirm-open / reveal-only / unmapped (with prefix) / unknown Server (stories 28, 30–33, 35–36). Expose the builder through `locate64-wasm` so the web Action bar uses it.

**Blocked by:** None; external prerequisite: Remap rules in the search-window model (`.scratch/search-window/issues/10`)

**Status:** ready-for-agent

- [ ] Round trip for non-ASCII and Windows Published paths
- [ ] Unknown action, missing or extra parameters, wrong scheme are rejected
- [ ] Decision: reveal by default; open → confirm; executables, scripts, `.lnk`, `.desktop`, `.app`, `.command` → reveal-only; unmapped → prefix for a Remap suggestion
- [ ] The web build produces the same link text as native
