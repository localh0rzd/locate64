# 22: Dates in the OS locale's format

**What to build:** The GUI shows dates and times in the OS locale's format and the local time zone, instead of the fixed `YYYY-MM-DD HH:MM` in UTC.

**Blocked by:** 01

**Status:** done

Every date in the GUI goes through `format::modified_text` (`crates/locate64-gui/src/format.rs`): the search window's Modified column and details, the Databases' "last updated", Update finish times, and now the Admin token and session dates and the sign-in link's expiry. It prints UTC in one fixed form. The desktop-integration spec gives the Platform trait a `locale()` that feeds the model inputs, but no date formatter uses it yet.

Questions for triage:

- Which library formats dates (ICU4X `icu_datetime`, which fits ADR 0008's ICU4X choice and builds for WASM for the web host, or something smaller)?
- Local time zone source on each OS, and how the formatter gets the locale (`locale()` on the Platform trait).
- One ticket for every date in the GUI, or split per window?

If built:

- [x] One formatting function takes the locale and the time zone; `modified_text` and its callers use it
- [x] Tests pin the output for a few fixed locales (e.g. en-US, de-DE, ja-JP) and time zones
- [x] The web host formats the same way, or the ticket says why not

## Triage (2026-11-30)

- Decided: a small crate, not ICU4X. Use `chrono` with its `unstable-locales` feature (locale-aware `%x` / `%X` / `%c` patterns from `pure-rust-locales`) and `chrono::Local` for the time zone (`iana-time-zone` underneath on Linux, Windows and macOS). Pick the short date + time form; keep it compact enough for the Modified column.
- The locale comes from `Platform::locale()` (a BCP 47 / POSIX string such as `de_DE.UTF-8`), mapped to a chrono `Locale`, falling back to `en_US` (or the current ISO-like form, implementer's pick) for unknown locales.
- The function takes the locale and the time zone explicitly (tests pass `chrono_tz`-free fixed offsets or `FixedOffset`), so tests pin en-US, de-DE and ja-JP at fixed offsets without touching the machine's settings.
- One ticket for every date in the GUI.
- The web host does not share this Rust code: it formats with the browser's `Intl.DateTimeFormat` (settings-window/17, search-window/17); add a note there.

## Comments

- Filed from settings-window/16's tokens-and-sessions pass, which listed it under "Not done" (2026-11-30).

## Notes (implementation)

- chrono's ja-JP short date (`2023年11月15日`) is longer than the OS short form; accepted under the chrono decision.
- Displayed dates are now in local time, while `modified:` / `created:` queries are whole UTC days (`docs/design.md`). Known mismatch, left for a follow-up.

### Done 2026-11-30

- `format::date_time_text(unix, locale, tz)` is the one formatter. It prints the locale's `%x` short date and the time without seconds, using the 12-hour form with AM/PM where the locale has one. `modified_text` now feeds it the OS locale and `chrono::Local`, so every GUI date goes through it: Modified and Created, preview details, archive entries, Update finish times, "last updated", tokens, sessions and the sign-in link expiry.
- The locale comes from `LC_ALL`, then `LC_TIME`, then `LANG` on Linux, and from `native_locale()` elsewhere. Script subtags are dropped, a bare language maps to its home region, and anything else falls back to en_US.
- Tests pin en-US (`11/14/2023 05:13 PM` at UTC-5), de-DE (`14.11.2023 22:13`), ja-JP (`2023年11月15日 07:13` at UTC+9), the fallback, the env order and out-of-range timestamps, which print as the plain number. Tests that check dates use `pin_date_format`; the `LC_ALL=ja_JP.UTF-8 TZ=Asia/Tokyo` run passes too.
- Not hand-checked in the GUI window; the strings are pinned by the tests.
- On Linux, dates read `LC_ALL` → `LC_TIME` → `LANG` instead of `Platform::locale()`. That function follows `LC_MESSAGES`, the UI language, so a setup with `LANG=en_US.UTF-8` and `LC_TIME=de_DE.UTF-8` would show US dates. On other OSes, dates use `native_locale()`.
