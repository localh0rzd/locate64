# 11: Open with on Windows

**What to build:** The Windows backend of Open with (story 16 of the spec): `handlers_of` via `SHAssocEnumHandlers` (name, icon, default flag; the handlers common to every selected file, as on Linux), `open_with` launching the chosen handler with the files (`IAssocHandler::Invoke`), and `system_open_with_dialog` (`SHOpenWithDialog`). Split off from desktop-integration/02, whose Windows `open`, `reveal` and `copy_paths` landed without it; 04 built Open with on Linux only.

**Blocked by:** desktop-integration/02

**Status:** done

- [x] The Open with ▸ submenu lists the Windows handlers for the selected files, default first
- [x] Choosing one launches it with the files; "Other..." opens the system Open with dialog
- [x] Tests that launch apps stay `#[ignore]`d (run by hand)

## Comments

- Implemented in `crates/locate64-gui/src/desktop/windows_handlers.rs`: `handlers_of` enumerates the recommended `SHAssocEnumHandlers` handlers for the file's extension (id = `GetName`, name = `GetUIName`, icon = `path,index` from `GetIconLocation`); the default is the one whose executable matches `AssocQueryString(ASSOCSTR_EXECUTABLE)` and is listed first. `open_with` re-finds the handler by id and calls `Invoke` with a `SHCreateDataObject` of the files; `system_open_with_dialog` is `SHOpenWithDialog`. Real enumeration is tested; `Invoke` and the dialog are `#[ignore]`d tests (`windows_open_with::open_with_launches_the_handler_with_the_files`, `the_system_dialog_opens`) and have not been run: check them by hand with `--ignored`. Data-object construction is tested (CF_HDROP / shell ID list offered). The handler icon string is not drawn yet (the UI TODO is desktop-integration/06).

- Review fixes: handlers without an id are skipped; default found by full executable path first, then file name; packaged-app `@{...}` icon strings are resolved with `SHLoadIndirectString` or dropped; folders have no handlers; `open_with` groups files by extension and invokes per group, mapping HRESULTs through `win_error` (cancelled is Ok); `system_open_with_dialog` runs `SHOpenWithDialog` on its own STA thread and returns after the existence check. Decision: the dialog uses `OAIF_EXEC` only (no `OAIF_ALLOW_REGISTRATION`), so the app never offers to change file associations. Invoke and the dialog are still unrun (by-hand `--ignored` tests).

- Second-review fixes: exactly one handler is marked default when the shell has a default. On this machine `AssocQueryString(ASSOCSTR_EXECUTABLE)` fails for `.png` (Photos, a packaged app) and the handler id is `Photos`, so none was marked; the shell default is now taken from EXECUTABLE, else APPID, else FRIENDLYAPPNAME, and the marked handler is the id equal to the executable path, else the first with its file name, else the first handler (never more than one; none if the shell has no default). Real-enumeration test `a_file_type_with_a_default_app_has_exactly_one_default_handler` (.txt and .png) was red first. Also: `file_type_of` helper shared by `handlers_of` and `open_with` (folder check, group key, shell `.ext` key); fallback display name keeps the file name's case; `open_with` doc says earlier groups may already have launched when a later one errors; removed the redundant outer `ComScope` in `system_open_with_dialog`; fixed the macOS comment in `desktop.rs`; `Win32_System_Com_StructuredStorage` moved to a Windows dev-dependency (only the data object test's `ReleaseStgMedium` needs it) and the windows-sys feature comment names the Open with APIs. The by-hand `--ignored` tests (`open_with_launches_the_handler_with_the_files`, `the_system_dialog_opens`) were still NOT run: the permission classifier denied launching them in this session; run `cargo test -p locate64-gui --test integration windows_open_with -- --ignored --test-threads=1` by hand.

- Third-round fixes: each shell answer is matched against what it identifies (`ShellDefault::{Executable, AppId, FriendlyName}`): EXECUTABLE against the handler id (full path, then file name), APPID against the id, FRIENDLYAPPNAME against `GetUIName` (case-insensitive); answers are tried in that order and at most one handler is marked. The "first handler" fallback is removed: a shell default that is not a recommended handler marks none. Tests: `the_default_handler_is_the_app_the_shell_names` (the default's name/id equals what `AssocQueryString` says), `a_type_with_a_shell_default_among_its_handlers_has_exactly_one_default` (skips a type with no shell default, as on a bare `windows-latest` runner), `a_text_file_has_named_handlers_with_unique_ids` (tolerates an empty list); unit tests for each answer kind. `file_type_of` returns a `FileType { group, shell_key }`, the group built from the extension. Check by hand: `SHOpenWithDialog` is called with no owner window, so the dialog may open behind the app; look for this in the `--ignored` run (still not run: `the_system_dialog_opens` and `open_with_launches_the_handler_with_the_files`).

- 2026-12-04, orchestrator: by hand on the Windows 11 VM (debug build, scratch PNG). Done.
  - **The list:** both the Action bar's Open with and the context menu's Open with show the "Open with" window with Photos (default), Snipping Tool and Paint, then "Choose another app…" and Cancel.
  - **A handler:** Paint started as `mspaint.exe "<...>\media\splashscreen.scale-400.png"`.
  - **Other…:** "Choose another app…" started `OpenWith.exe -Embedding` and the system "Open with" dialog showed.
  - **The `--ignored` run:** `open_with_launches_the_handler_with_the_files` and `the_system_dialog_opens` both passed.
  - **Seen, not fixed:**
    - The "Open with" window opens at the OS default position (top left of the screen), not over the main window.
    - Once it opened behind other windows and was not in the foreground, so it looked as if nothing happened. Giving it the main window as owner (or centring it on the main window) would fix both. Small; no ticket filed.
