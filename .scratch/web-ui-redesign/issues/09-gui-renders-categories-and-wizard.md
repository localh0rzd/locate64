# 09: Desktop GUI: Settings categories and the add-folder wizard

**What to build:** The Slint Settings window renders ticket 02's categories (list on the left, as in the web dialog) and ticket 07's wizard for a Server's folders, executing the browse call. Tools ▸ Settings, the gear and Ctrl+, open it at the requested category. See spec story 23.

**Blocked by:** 02, 07

**Status:** done

- [x] Hand check: every existing section is reachable from exactly one category
- [x] Hand check: add and edit a folder on a test Server through the wizard

## Comments

- 2026-12-09: implemented and committed; only the on-screen hand checks are left (ready-for-human). The category list is on the left (`settings_page.rs` decides which drawn sections each category shows; `admin_line_shown` places the Server-admin Update history rows, since the model exposes sections per category, not per row). The wizard is a separate non-modal window (`FolderWizardDialog`, rendered from `view.folder_wizard` by `settings_wizard_page.rs`), which is also what keeps Web links reachable while it is open, as web-links/05 asked; the "Show web links" button is gone. `BrowseFolder` now carries `storage` and `pin`. Entry points: "Add a folder…" on a Server line, "Edit…" on each Root line, Tools ▸ Add a folder…, and `OpenSettings { category }` for Tools ▸ Settings, the gear and Ctrl+, (an already-open window asked for no category is only raised). Core: a wizard asked for before the admin check answers is held (`pending_wizard`) and opens on the next `ConnectionTested` if the viewer is that Server's Admin; it is dropped on any other answer, sign-out, or a category change; a second `FolderWizardOpened` for the same Server keeps the open wizard. Not rendered in the GUI (gap from before): Remap, Protocol, Guest access, API tokens, Saved searches sections. To hand check: the two boxes above, Tools ▸ Add a folder… with Settings closed (opens once the connection test answers), and a guest Server's "Sign in" still filling the Add a Server form.

- 2026-12-14, orchestrator: hand check by an agent on a nested desktop against a running Server (2026-12-14), light theme: each drawn section is in one category (General: Appearance, Files, History, Thumbnails; Indexed folders: Databases, Schedule, the Server's folders; Web links; Account: Servers, Synced indexes; Server: Update history, Users, Access rules). Through the wizard a folder was added to a new Database, then edited (skip `node_modules/`), and the Server had both. The wizard's layout has faults: native-ui-overhaul/20. The sections the desktop does not draw are still missing (see settings-window/16). Done.
