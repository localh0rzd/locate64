# 05: Web app: Settings as a dialog with categories

**What to build:** The Svelte host renders the settings model as a modal dialog over the search window instead of a separate page: a category list on the left (label and note), the chosen category's sections on the right, a stacked layout below 700px. It opens on `OpenSettings` and from the `settings` route; Escape, the close button and a click on the backdrop close it; focus is trapped and returns to where it was. The existing section components (`Settings.svelte`, `components/admin/`) move under the categories unchanged in behaviour. A menu bar (File, Edit, View, Tools, Help) appears in the search window with Tools ▸ Settings and the gear. No `style=` markup (CSP). See spec stories 1–3, 5, 8.

**Blocked by:** 02 (04 for the read-only category)

**Status:** ready-for-agent

- [ ] jsdom: opens from Tools, the gear, Ctrl+, and the `settings` route; Escape closes; focus returns
- [ ] jsdom: categories come from the view for Admin, User and Guest
- [ ] The Admin sections still pass `web/tests/settings-admin.test.ts`

## Comments
