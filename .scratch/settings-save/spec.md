# Spec: Settings save each change; one footer button; one button style rule

Status: done

Vocabulary follows CONTEXT.md (no new terms). Settled in a grilling session on 2026-12-15; the decision and the rejected window-wide Save / Cancel are in ADR-0019. Builds on native-ui-overhaul/08 ("Settings save every change at once"): read its section "Saving Settings" in `.scratch/native-ui-overhaul/spec.md` first.

Prototype: `prototype/settings-save/index.html` on branch `prototype/settings-save` (one file; `git show prototype/settings-save:prototype/settings-save/index.html > /tmp/p.html` and open it in a browser). Its `Model` script is the agreed behaviour of the footer, Esc / ×, the close question and partial failure.

## Problem Statement

Since native-ui-overhaul/08 most of the Settings window saves each change when it is made, but not all of it:

- Web links are edited as a draft and sent with their own **Save** button (not styled as primary).
- Schedule, the Server's Public URL and the per-mount thumbnail limits have a **Set** / **Set limit** button.
- Server Database and Access rule forms have their own Save / Add rule.

So the user cannot tell where an explicit save is needed. Closing the window also loses work silently: unsaved Web link rows and open inline forms are dropped. The window has no Close button, and Esc does nothing on the desktop.

Buttons have no consistent rule either. `primary: true` is set button by button (Web links' Save is not primary, Schedule's Set is), our own accent colour (`Pal.accent`) is used on no button, and destructive buttons look like any other.

## Solution

### Saving

- Every change is saved when it is made: a check box or choice when it changes, a text field on Return or when focus leaves it. This was already the rule and now has no exceptions:
  - **Web links**: each row is sent when it is committed (the list is sent whole, as today). A new row that is not valid yet shows its error under the field and is not sent. Removing a row asks first, like every removal. There is no Save button and no draft, so the folder wizard no longer refuses to finish a web link while "Web links has unsaved edits".
  - **Schedule**: the time or hour count is set on Return or when focus leaves it. Changing the mode (every day at / every N hours) sets nothing by itself, but it is pending like typed text: the field gets a text that fits the mode (the timer's, else 03:00 / 6), and the footer reads Save. "Remove the timer" stays in the ⋯ menu.
  - **Public URL** and **per-mount thumbnail limits**: committed like every other field. Their Set / Set limit buttons go.
- Creating something keeps its own confirm button, because it creates rather than saves a setting: the inline Server Database and Access rule forms (Save / Add rule), Add User, Reset password, Add Server and the folder wizard (Next / Finish).
- Each committed field (or check box, or row) shows a short **✓ Saved** next to it that fades after about 2 s. A write to a Server shows **Saving…** until the Server answers. An error appears under the field as today.

### The footer and closing

- The window gets a footer with one button at the right.
- It reads **Close** (neutral) while nothing is **pending**. Pending means either:
  - a text field holds typed text that is not committed: still being typed, invalid, or refused by the Server; or
  - an inline form (Server Database, Access rule) or a new Web link row has something typed or chosen in it.
  An open form left as it opened is not pending.
- It reads **Save** (accent) while something is pending. Save:
  1. commits every pending field;
  2. submits every open form that has content (empty ones are closed);
  3. waits for the Server's answers;
  4. closes the window.

  If anything is invalid, refused or fails, the window stays open, the error shows where the problem is, and everything that did succeed stays saved. While waiting, the footer says "Saving, then closing…".
- **Esc** and the title bar's **×** (on the web also a click on the backdrop and the browser's Back or Forward):
  - with nothing pending they close the window;
  - with something pending they ask "Save your changes before closing?", list what is pending, and offer **Keep editing** / **Discard** / **Save**. Save does exactly what the footer's Save does; Discard drops the typed text and open forms and closes.
- This replaces today's close, which silently commits valid typed text and silently drops forms and Web link rows.

### Buttons

- Each window, dialog or inline form has exactly one accent button: its main way forward. Examples: the footer's Save, Add rule / Save rule, Add web link, Next / Finish, Connect / Add Server, the accept button of a question.
- A dialog whose purpose is to destroy something (Delete User, Remove Server, Remove web link, Delete Database, Revoke, …) fills that button red (`Pal.error`) instead of accent. Its text names the action, as today.
- Destructive items in a ⋯ menu have red text, where the platform's menu allows coloured items.
- A row's Remove button (Remove Root, remove an exclusion, Remove on a web link) stays neutral, because it asks first.
- Close (footer and dialogs such as Sessions and tokens) is neutral.

## Out of scope

- Moving any immediate action (Update now, Stop, Sign in, Sign out, Trust certificate, …) into the save model. They stay buttons that act at once.
- Drawing the sections the desktop does not draw yet (settings-window/26).
- The search window's buttons.

## Testing

- The core model owns "pending", the footer's label, Save-then-close, the close question and partial failure. All of it is tested in `locate64-core` like native-ui-overhaul/08, including the seeded random model test (`tests/settings_window_model.rs`), which gains the new events.
- Desktop and web are hand checked as usual: private headless gnome-shell + Xwayland, light and dark, default and minimum size.
