# 08: CLI shows Folder size

**What to build:** `locate64 search` shows Folder size for directory Hits in columns output and includes Folder size and Entry count in JSON/NDJSON output, so it can be used in the terminal and in scripts. The CLI only renders what core returns.

**Blocked by:** 02 (`type:dir size:` filters folders by Folder size); external prerequisite: `locate64 search` with columns and JSON/NDJSON output must exist

**Status:** ready-for-agent

- [ ] Columns output shows Folder size in the size column for directories
- [ ] JSON/NDJSON output adds Folder size and Entry count fields for directory Hits
- [ ] `locate64 search 'type:dir size:>1G'` returns big folders
