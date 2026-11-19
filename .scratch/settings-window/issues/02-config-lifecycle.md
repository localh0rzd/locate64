# 02: Unapplied changes, external edits and opening the config file

**What to build:** Close with unapplied changes asks for confirmation; "config reloaded from disk" while dirty asks reload or overwrite, and while clean reloads silently; the host writes atomically (temp + rename); an "open config file in editor" command (stories 4–9).

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Close while dirty produces a confirmation; confirming discards
- [ ] External change while dirty offers reload/overwrite; while clean, the view updates
- [ ] "Open config file" emits the editor command with the config path
