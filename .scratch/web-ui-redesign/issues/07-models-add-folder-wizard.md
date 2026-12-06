# 07: Settings model: the add-folder wizard

**What to build:** A wizard sub-model of the Indexed folders category with steps **Folder** (browse via `BrowseFolder(path)` → ticket 06's API; Up, breadcrumbs, typed path) → **Where it shows** (Source: an existing Database or a new one named after the folder; Published path, defaulting to the Scan path; an example Hit line) → **What to skip** (presets `.git`, `node_modules`, caches, thumbnails; own patterns checked like Global exclusions; a sample of skipped entries from the listing) → **Web link** (optional; the web-links spec's validation). Back, Next, Finish; Next is disabled with the reason when a step is invalid. Finish emits the existing Admin calls (create Database, add Root) and the Web link store call if one was given; Server field errors return to the step they belong to. "Edit…" on a Root opens the wizard on it and Finish replaces the Root. With no Databases, opening Indexed folders opens the wizard. Native: the same wizard for a Server's folders; local Databases keep the OS folder picker. See spec stories 9–15.

**Blocked by:** 02, 06 (web-links/04 for the last step; without it the step is hidden)

**Status:** ready-for-agent

- [ ] Each step's validation and the suggested Source and Published path
- [ ] Finish emits exactly the calls for add and for edit; a Server field error reopens the right step
- [ ] Empty Server opens the wizard

## Comments
