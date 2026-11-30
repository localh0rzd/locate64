# 22: Dates in the OS locale's format

**What to build:** The GUI shows dates and times in the OS locale's format and the local time zone, instead of the fixed `YYYY-MM-DD HH:MM` in UTC.

**Blocked by:** 01

**Status:** needs-triage

Every date in the GUI goes through `format::modified_text` (`crates/locate64-gui/src/format.rs`): the search window's Modified column and details, the Databases' "last updated", Update finish times, and now the Admin token and session dates and the sign-in link's expiry. It prints UTC in one fixed form. The desktop-integration spec gives the Platform trait a `locale()` that feeds the model inputs, but no date formatter uses it yet.

Questions for triage:

- Which library formats dates (ICU4X `icu_datetime`, which fits ADR 0008's ICU4X choice and builds for WASM for the web host, or something smaller)?
- Local time zone source on each OS, and how the formatter gets the locale (`locale()` on the Platform trait).
- One ticket for every date in the GUI, or split per window?

If built:

- [ ] One formatting function takes the locale and the time zone; `modified_text` and its callers use it
- [ ] Tests pin the output for a few fixed locales (e.g. en-US, de-DE, ja-JP) and time zones
- [ ] The web host formats the same way, or the ticket says why not

## Comments

- Filed from settings-window/16's tokens-and-sessions pass, which listed it under "Not done" (2026-11-30).
