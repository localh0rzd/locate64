# 08: Verify and ship the transliteration preset

**What to build:** The risk in design.md §8: verify that ICU4X (pinned `icu_experimental`) covers `Any-Latin`-style transliteration to ASCII for the scripts we care about (at least Cyrillic, Greek, CJK, Arabic, Hebrew), and measure the data size it adds to the wasm32 build. If both are acceptable, add the transliteration preset behind the `Transform` trait. If not, record the findings and keep the preset compiled out, without changing the trait.

**Blocked by:** 07

**Status:** wontfix

- [ ] Findings recorded (coverage per script, WASM data size) in `docs/` or as a comment on this issue
- [ ] Decision taken with the maintainer: ship or keep compiled out
- [ ] If shipped: `moskva` finds `Москва`, and `Москва` still finds it
- [ ] If shipped: the preset can be compiled out by a feature flag

## Comments

- 2026-11-19, maintainer: Deferred. Do not pick this up yet. Until it is done, the transliteration preset stays compiled out, and the settings Transform choice lists only the presets that are compiled in.
- 2026-11-20, maintainer: Decision: do not ship the transliteration preset for the time being. Closed as wontfix without running the ICU4X coverage and WASM size checks. The preset stays compiled out and the `Transform` trait is unchanged. To revisit, reopen and split into a research ticket (coverage + WASM size) followed by an implementation ticket.
