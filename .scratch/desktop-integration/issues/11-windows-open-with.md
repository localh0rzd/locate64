# 11: Open with on Windows

**What to build:** The Windows backend of Open with (story 16 of the spec): `handlers_of` via `SHAssocEnumHandlers` (name, icon, default flag; the handlers common to every selected file, as on Linux), `open_with` launching the chosen handler with the files (`IAssocHandler::Invoke`), and `system_open_with_dialog` (`SHOpenWithDialog`). Split off from desktop-integration/02, whose Windows `open`, `reveal` and `copy_paths` landed without it; 04 built Open with on Linux only.

**Blocked by:** desktop-integration/02

**Status:** ready-for-agent

- [x] The Open with ▸ submenu lists the Windows handlers for the selected files, default first
- [ ] Choosing one launches it with the files; "Other..." opens the system Open with dialog
- [x] Tests that launch apps stay `#[ignore]`d (run by hand)

## Comments

- Implemented in `crates/locate64-gui/src/desktop/windows_handlers.rs`: `handlers_of` enumerates the recommended `SHAssocEnumHandlers` handlers for the file's extension (id = `GetName`, name = `GetUIName`, icon = `path,index` from `GetIconLocation`); the default is the one whose executable matches `AssocQueryString(ASSOCSTR_EXECUTABLE)` and is listed first. `open_with` re-finds the handler by id and calls `Invoke` with a `SHCreateDataObject` of the files; `system_open_with_dialog` is `SHOpenWithDialog`. Real enumeration is tested; `Invoke` and the dialog are `#[ignore]`d tests (`windows_open_with::open_with_launches_the_handler_with_the_files`, `the_system_dialog_opens`) and have not been run: check them by hand with `--ignored`. Data-object construction is tested (CF_HDROP / shell ID list offered). The handler icon string is not drawn yet (the UI TODO is desktop-integration/06).

- Review fixes: handlers without an id are skipped; default found by full executable path first, then file name; packaged-app `@{...}` icon strings are resolved with `SHLoadIndirectString` or dropped; folders have no handlers; `open_with` groups files by extension and invokes per group, mapping HRESULTs through `win_error` (cancelled is Ok); `system_open_with_dialog` runs `SHOpenWithDialog` on its own STA thread and returns after the existence check. Decision: the dialog uses `OAIF_EXEC` only (no `OAIF_ALLOW_REGISTRATION`), so the app never offers to change file associations. Invoke and the dialog are still unrun (by-hand `--ignored` tests).
