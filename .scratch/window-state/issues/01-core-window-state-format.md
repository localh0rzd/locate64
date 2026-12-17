# 01: Core: the Window state fragment format

**What to build:** A `window_state` module in `locate64-core` with a `WindowState` value and lenient `to_fragment` / `from_fragment`, as the spec's "Format (core)" describes:
- readable `key=value` pairs joined by `&`, values percent-encoded;
- keys `q`, `src`, `hit` (`<database>:<published path>`, each part encoded), `view`, `cols`, `sort`, `preview`, `pw`, `ts`, `viewer`, `cat`;
- a value equal to its default is left out, so an all-default state gives an empty fragment;
- no version key; unknown keys and values that do not parse are ignored one by one while the rest applies.

The value reuses the existing types (`ViewMode`, `Column`, `Order`, `SettingsCategory`, `SourceId`) rather than strings. Pure code: no model changes yet.

See spec stories 1–6 and 9.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Round trip of every key, with a Query and Published paths containing `&`, `=`, `#`, `:`, `,`, `%`, spaces and non-ASCII characters
- [ ] Defaults are left out; an all-default state is the empty string
- [ ] An unknown key, and an unparseable value for each key, are ignored while the other keys apply

## Comments
