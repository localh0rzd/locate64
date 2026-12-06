# Spec: Web links

Status: ready-for-agent

Vocabulary follows CONTEXT.md (**Web link**, Published path, Permission, Guest). The decision to store and resolve Web links on the Server is ADR-0016. The look was settled by the web UI prototype (variant A, 2026-12-05; see `web/src/prototype/NOTES.md` on the prototype branch named in the web-ui-redesign spec). The prototype is throwaway; this spec is what gets built.

## Problem Statement

I run a locate64 Server next to a web file server (copyparty) that shares the same folders. People who search my Server find a file but can't do anything with it unless they have the share mounted and a Remap rule set up. I want to tell locate64 once that `/media` is served at `https://files.example.net/media`, so every Hit under it has an "Open in browser" that goes straight to the file. Some Users have their own web server for a folder and want their own link for it. People who may only see a file's name in locate64 should still get the link: my web server decides whether they get the file.

## Solution

The Server stores **Web links**: Published path prefix → URL. The Admin's links apply to everyone; a User may add their own, which only they see and which win over the Admin's for the same prefix. For each Hit it returns, the Server works out the viewer's address (longest matching prefix, the rest of the path appended with each segment percent-encoded) and adds it as `web_link`. This holds whatever the viewer's Permission: `metadata` only stops locate64 itself from sending the bytes. The search-window model turns `web_link` into a globe marker on the row, "Open in browser" and "Copy link" in the row menu and the Preview, and the Settings model gets a Web links category. The desktop GUI and the web app render both.

## User Stories

1. As an Admin, I want to add a Web link from a Published path prefix to a URL, so that everyone's Hits under it can open in a browser.
2. As an Admin, I want to edit and remove Web links, so that I can follow my web server's layout.
3. As an Admin, I want a "try a path" box that shows the address a Published path gets, so that I can check the link before people use it.
4. As an Admin, I want to set a folder's Web link while adding or editing that folder, so that I don't have to find a separate screen.
5. As an Admin, I want the URL checked (absolute `http`/`https`, no query or fragment) as I type, so that a typo can't produce broken links.
6. As a User, I want Hits with a Web link marked with a globe, so that I can see which ones open in a browser.
7. As a User, I want "Open in browser" and "Copy link" on such a Hit (row menu, Preview, keyboard), so that I can open it or send the address to someone.
8. As a User, I want to see the Admin's Web links (read-only), so that I know where they point.
9. As a User, I want to add my own Web links, seen only by me, that win over the Admin's for the same prefix, so that I can use my own web server.
10. As a User, I want "Add a web link for me…" on a folder's row menu, prefilled with its path, so that adding one is quick.
11. As a Guest, I want Hits I may open to have their Web link, so that I can get the file without an account.
12. As a User or Guest who may only see a file's name, I want its Web link anyway, so that the Hit isn't a dead end; the web server decides whether I get in.
13. As a desktop user, I want the same globe, Open in browser and Copy link in the GUI, so that both apps behave alike.
14. As a client author, I want `web_link` as an optional Hit field, so that old clients keep working.

## Implementation Decisions

- **Store.** A `web_links` table in the Server's store: `id`, `prefix` (a Published path, absolute, normalised without a trailing slash except `/`), `url`, `owner` (null for the Admin's, else a User id). Unique on (`owner`, `prefix`). Deleting a User deletes their links. Seed file key `web_links = [{ prefix, url }]` seeds the Admin's links, idempotently like the other seeded settings.
- **Resolution** is a pure core function, `web_link(published, rules) -> Option<String>`, in `locate64-core` (new module `web_link.rs`): rules are the Admin's then the User's own; the longest prefix that matches on a segment boundary wins, and on equal prefixes the User's wins. The remainder's segments are percent-encoded as `encodeURIComponent` does and joined with `/` onto the URL (one `/` between, whatever the URL ends with). The Server calls it per Hit; nothing else computes links.
- **Permission.** The link does not depend on the viewer's Permission (decided 2026-12-06, replacing the prototype's "no link for a name-only Guest Hit"). The target server does its own access checks; a viewer may follow a link it then refuses.
- **API.**
  - `GET /api/v1/web-links`: for a User, `{ admin: [...], own: [...] }`; for the Guest, `{ admin: [...] }` filtered to prefixes it can see.
  - `PUT /api/v1/admin/web-links` (Admin): replaces the Admin's list; field errors per row (`invalid_prefix`, `invalid_url`, `duplicate_prefix`).
  - `PUT /api/v1/web-links/own` (any User, not the Guest): replaces the caller's own list, same errors.
  - Hit JSON (search, paged search, Streaming mode): optional `web_link`.
- **Core models.** `WireHit`/`Hit` carry `web_link`. The search-window model shows a globe on the row when present and offers the actions `OpenWebLink` and `CopyWebLink` (host commands `OpenUrl(url)` and `CopyText(url)`); they are absent, not disabled, without a link. The settings model gets a **Web links** category: for the Admin an editable list plus "try a path"; for a User the Admin's read-only and their own editable; none for the Guest. The add-folder wizard's last step (web-ui-redesign) edits the Admin's link for the new folder through the same list.
- **Hosts.** The GUI opens the URL with the OS's default browser (the existing open-with-default-app path, but for a URL) and copies with the clipboard it already uses. The web app opens with `window.open(url, "_blank", "noopener")` and copies with `navigator.clipboard`.

## Testing Decisions

- **Core:** table tests for `web_link`: longest prefix, segment boundary (`/media` does not match `/mediathek`), `/` as a prefix, own over Admin on equal prefixes, encoding of spaces, `#`, `?`, `%`, non-ASCII and a trailing slash on the URL.
- **Server**, API test style: links resolve on Hits for a User; own links override and are invisible to other Users; a `metadata`-only Hit has its link for the Guest and for a User; the Guest's `GET /web-links` hides prefixes outside its rules; validation errors; seed idempotence; deleting a User drops their links.
- **Models:** event/command tests for the globe, the two actions and their commands, and the settings category per viewer (Admin edit, User read-only plus own, Guest none).
- **Web:** jsdom tests that Open in browser calls `window.open` with the address and Copy link writes it. **GUI:** the existing hand check list gains "open a Web link".
- SSD-friendly builds (`scripts/cargo-dirs.sh`, one test binary per crate).

## Out of Scope

- Checking that the target web server actually serves the file.
- Per-Database or per-Guest Web links, links with query strings, or templated URLs. Prefix → URL covers copyparty, nginx autoindex and similar.
- Web links for local Hits (local Index, Synced index): the rules are not exported (ADR-0016).
- Signing or expiring the URLs.

## Further Notes

- A Web link exposes a URL, not a credential. If the web server needs a login, the viewer logs in there.
- The prototype modelled Web links as Remap rules with a URL target; ADR-0016 says why that was dropped.
