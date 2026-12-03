# 11: Open with on Windows

**What to build:** The Windows backend of Open with (story 16 of the spec): `handlers_of` via `SHAssocEnumHandlers` (name, icon, default flag; the handlers common to every selected file, as on Linux), `open_with` launching the chosen handler with the files (`IAssocHandler::Invoke`), and `system_open_with_dialog` (`SHOpenWithDialog`). Split off from desktop-integration/02, whose Windows `open`, `reveal` and `copy_paths` landed without it; 04 built Open with on Linux only.

**Blocked by:** desktop-integration/02

**Status:** ready-for-agent

- [ ] The Open with ▸ submenu lists the Windows handlers for the selected files, default first
- [ ] Choosing one launches it with the files; "Other..." opens the system Open with dialog
- [ ] Tests that launch apps stay `#[ignore]`d (run by hand)

## Comments
