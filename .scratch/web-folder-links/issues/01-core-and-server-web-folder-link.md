# 01: Core and Server: the `web_folder_link` Hit field

**What to build:** `web_folder_link(published, kind, rules) -> Option<String>` in `locate64-core/src/web_link.rs`. The folder is the Hit itself for a `Dir`, otherwise its parent Published path (a symlink counts as a file). Resolve the folder with `web_link`, then append `/` unless the result already ends in one. `Hit`, `HitJson` and `WireHit` gain an optional `web_folder_link` (left out when `None`). The Server sets it next to `web_link` (`api.rs`, per Hit) in search, paged search and Streaming mode. See spec stories 3, 7, 9 and "Implementation Decisions".

**Blocked by:** none

**Status:** done

- [x] Table tests:
  - file → parent; folder → itself; symlink → parent; one trailing `/`, never doubled
  - Hit at `/media` with only a `/media` rule → `None`; with `/` and `/media` rules → the `/` rule's address
  - a file directly in a prefix folder → rule URL + `/`; encoding as in `web_link`; Windows-form paths
- [x] A `WireHit` without the field deserializes; `HitJson` omits it when `None`
- [x] Server API tests: the field is present in search, paged search and Streaming mode; an own rule wins; a `metadata`-only Hit has it

## Comments

- 2026-12-15, done: `web_folder_link` in `web_link.rs` uses `index::parent_path` (`/C:/x` → `/C:`, `//host/share/x` → `//host/share`). The Server sets it in `Prepared::linked`, the one place search, paged search and Streaming mode link their Hits. Server tests cover a folder at the rule's prefix and a later page.
