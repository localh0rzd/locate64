# Web links are Server rules, resolved per viewer by the Server

An Admin wants to send people from a Hit to a web file server (copyparty, say) that serves the same folders, so a User or Guest without a mount can still open the file. We store these **Web links** on the Server, as Published path prefix → URL rules, and the Server attaches the resolved address to each Hit it returns (`web_link` in the Hit JSON). The longest matching prefix wins; the rest of the Published path is appended segment by segment, each percent-encoded. The Admin's links apply to everyone; a User may add their own, which only they see and which win over the Admin's on the same prefix. Every Hit under a linked prefix gets its Web link, whatever the viewer's Permission: `metadata` only means locate64 will not send the bytes, and the target server enforces its own access. For a viewer without a mount, that link is what makes a name-only Hit useful.

## Considered Options

- **A Remap rule whose target is a URL**: rejected, although the first prototype modelled it that way. Remap rules are per client and live in each client's config or browser storage, so the Admin could not set a link once for everyone, and a Guest has nowhere to keep one.
- **The clients resolve the link from rules they download**: rejected. It would need the User's own links on every client and a second implementation in each; resolving on the Server keeps one, and the web app and the desktop GUI only render the field.
- **No Web link on Hits the viewer may see only by name**: chosen at first for the Guest (2026-12-05), then dropped (2026-12-06). It made name-only Hits a dead end for anyone without a mount, and it protected nothing: the target server decides who gets the file. The cost is that a viewer may follow a link the target server then refuses.
- **Per-Database "suggested" links, like suggested Remap rules**: rejected. Web links are about where the files are served, not which Database indexed them; one prefix can span Databases.

## Consequences

- The Server gains a `web_links` store (owner: the Admin or a User), Admin and own-links endpoints, and resolution in search, paged search and Streaming mode.
- `HitJson` / `WireHit` gain an optional `web_link`; old clients ignore it, new clients treat a missing one as "none".
- Local Hits (a local Index, a Synced index) have no Web link: the rules are not exported.
- The Web folder link (`web_folder_link`, 2026-12-15) follows the same rule: the Server resolves the folder's own Published path rather than letting clients trim the file's address, which would go wrong for a Hit at a rule's prefix.
- Changing a link changes the next search's Hits; Hits already on screen keep their old address until searched again.
