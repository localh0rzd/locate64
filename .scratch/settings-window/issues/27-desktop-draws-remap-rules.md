# 27: Desktop: draw the Remap rules section

**What to build:** The desktop Settings window draws the Remap rules section. Today the settings model has it (`ViewState.remap`, `RemapView`), but `crates/locate64-gui/ui/settings.slint` draws nothing for it, so a Windows user can only map a Server's Published paths to a drive letter (`Z:\`) or a share (`\\nas\media`) by editing `config.toml` by hand. This ticket carves the Remap rules out of settings-window/26.

The model side is done and tested (settings-window/10, `crates/locate64-core/src/settings_window/remap.rs`, `tests/settings_window_remap*.rs`). The host commands are done in `crates/locate64-gui/src/settings.rs` (`CheckPathExists` → `RemapTargetChecked`, `FetchRemapSuggestions` → `RemapSuggestionsReported`, `WriteConfig`). The search window already follows edited rules live (native-ui-overhaul/14). What is missing is only the drawing and its wiring:

- A rows module `crates/locate64-gui/src/settings_remap_rows.rs` in the style of `settings_web_links_rows.rs`: `RemapView` as flat lines the Slint list switches on, each control mapped to one model event. The window decides nothing; the model's view says what is shown.
- The section on the page of the category the model puts it in (`SettingsCategory::WebLinks`, "Paths on this computer"), below Web links.
- What it shows and sends is specified in settings-window/16, "Pass scope from settings-window/10": the `first_match_wins` text; per Server an ordered list of rules with editable `from` / `to`, Remove, reorder by Alt+Up / Alt+Down (drag only if the existing Slint lists already offer a drag pattern; otherwise Move up / Move down buttons are enough, and say so in the comments); the add form (`RemapRuleAdded`); `RemapServerView.error`; the per-rule `target_warning`; "Test a path" (`RemapTestPathEdited`) with the matched row highlighted and the result shown; "Import suggested rules" with progress, error, the check list (`already_present` disabled) and Import selected / Cancel.
- English texts in `crates/locate64-gui/src/format.rs` for every `settings-remap-*` id the section can show (the web's English texts in `web/src/lib/messages.ts` are the wording to use), and the labels (Remap rules, Published path, Target on this machine, Add rule, Test a path, No rule matches, Import suggested rules, …).
- `settings_app::open_at_remap` (the search window's "add a Remap rule for this prefix") must land on this section with the draft filled in, now that it is drawn.
- Placeholders show a Windows example on Windows (`Z:\` / `\\host\share`) and a POSIX one elsewhere.
- Follows native-ui-overhaul's layout rules (spec) and the focus rule: nothing appears, disappears, moves or changes because focus moved.

**Blocked by:** none

**Status:** ready-for-human

- [x] GUI tests for the rows module: lines for no Server, one Server with rules, an error, a target warning, a test match and no match, import in progress / failed / listing; each control sends its model event
- [x] An add, edit, remove and reorder from the window changes `config.toml` (`[[servers."<url>".remap]]`) and the search window's Path column follows
- [x] `open_at_remap` opens on the section with the draft
- [ ] Hand check on Linux (nested Xwayland); hand check on Windows with a `Z:\` target

## Comments

- 2026-12-17: filed at the user's request (they need drive-letter targets in the Windows GUI). Taken out of settings-window/26, which keeps the other missing sections.
- 2026-12-18, close-out: implemented, two review rounds. Rows module `settings_remap_rows.rs`, section on the Web links page below Web links. Move up / Move down buttons and Alt+Up / Alt+Down instead of drag (no Slint list here offers drag). Rule fields save on Return or blur; a refused edit's reason and the target warning sit in a caption line each row always reserves. Model additions: `RemapServerView.error_row`, `moved_row`, `move_serial` (focus follows a moved rule); `RemapRuleDraftRequested` now opens the Web links category. Left for a person: the hand checks (layout, Alt+Up / Alt+Down focus, a `Z:\` target on Windows). Known limit: focus after a move lands on the Published-path field even when the target field had it.
