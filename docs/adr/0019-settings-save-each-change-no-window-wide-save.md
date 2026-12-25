# Settings save each change as it is made, with no window-wide Save / Cancel

The Settings window writes each change when it is made. A check box or choice is written when it changes. A text field is written on Return or when focus leaves it. The few places that still had their own Save or Set button (Web links, Schedule, Public URL, per-mount thumbnail limits) work the same way as every other field.

The footer has one button. It reads **Close** (neutral) while nothing is pending. It reads **Save** (accent) while a text field holds uncommitted typing, the Schedule's mode was changed and not yet set, or an inline form (Server Database, Access rule, new Web link, the suggested Remap rules of a Server Database, and on the web Add User and Reset password) has content, typed or chosen. Save commits and submits all of that, then closes the window. If anything is invalid or refused, the window stays open with the error where the problem is, and whatever did succeed stays saved. When something is pending, Esc, the title bar's × and on the web the browser's Back or Forward ask **Save** / **Discard** / **Keep editing**; otherwise they close the window. Creating something keeps its own confirm button: Add User, the folder wizard, Add Server, and the inline forms' Add / Save.

## Considered Options

- **A window-wide Save / Cancel footer that holds every edit as a draft**: rejected. One Save would write to the config file, the OS keychain, the OS timer and every administered Server's admin API. Each of those fails on its own, so "Cancel" could not undo half a Save. Immediate actions (Update now, Sign in, Add Server, Delete User) cannot be drafts, so they would act at once above a Save button that suggests otherwise. The window was built that way first. Issue `native-ui-overhaul/08` replaced it because of exactly this mix.
- **A Save / Cancel footer only for the local config, while Server administration acts at once**: rejected. It moves the inconsistency to a different line instead of removing it.

## Consequences

- The footer's Save cannot undo anything; only Discard (on close) can drop work that is still pending.
- Each committed field shows a short "Saved" mark next to it, and a write to a Server shows "Saving…" until the Server answers. Without per-section Save buttons, nothing else shows that a write went through.
- Buttons follow one rule. Each window, dialog or form has one accent button: its main way forward. A dialog that confirms destroying something fills that button red instead. Destructive items in a ⋯ menu have red text. A row's Remove button stays neutral because it asks first.
