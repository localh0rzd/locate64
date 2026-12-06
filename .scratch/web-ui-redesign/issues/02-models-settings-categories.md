# 02: Settings model: categories per viewer, and one way in

**What to build:** `SettingsCategory` and `SettingsView.categories` (ordered, with label and note ids) grouping the existing `SettingsSection`s as in the spec's mapping, filtered by viewer (Admin, User, Guest) and platform (native, web). `SettingsOpened { category }` and `CategoryChosen` select one; an unavailable category falls back to the first. In the search-window model, `MenuAction::Settings` (Tools menu, gear, Ctrl+, through the keyboard model) emits `OpenSettings { category: None }`; the User menu's "API tokens" becomes "Account…" and emits `OpenSettings { category: Some(Account) }`; a Guest's Sign in opens `SignIn`. English and German message ids. See spec stories 1, 3, 6, 8, 23.

**Blocked by:** none

**Status:** done

- [x] Category list per viewer matches the spec's table on the web; native lists General, Indexed folders, Web links, Account (Servers), and Server per administered Server
- [x] A request for a missing category opens the first
- [x] The three entry points emit `OpenSettings`; "API tokens" is gone from the User menu
- [x] No section is reachable from two categories

## Comments

- Thumbnails for the web Admin and Account's sign-in state / change password have no model sections yet; left for ticket 05 or a follow-up.
- The Guest's Remap rules live in General (web Guest only): the spec's table gives the Guest no Web links category, but the rules still apply to their Hits.
- Native has one Indexed folders category holding every administered Server's Databases (`ServerDatabases`); the Server category is per Server. Note for ticket 09.
