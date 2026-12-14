# 02: Copying works over plain http, with a toast

**What to build:** Every copy in the web UI (Copy path, Copy link, the sign-in link dialog) works when the page is served over plain `http://` on a LAN address, where `navigator.clipboard` is missing: fall back to a hidden textarea and `document.execCommand("copy")`. Each copy shows a short toast, "Copied" or "Couldn't copy", so a failure is never silent. One shared helper; `host.ts` and `SignInLinkDialog.svelte` use it. See spec, Clipboard.

**Blocked by:** none

**Status:** done

- [x] Unit test of the helper with `navigator.clipboard` undefined, rejecting, and working
- [x] Toast shown on success and on failure, localized (en, de)
- [x] Hand check: Copy path over `http://<lan-ip>:26464` in Firefox and Chromium

- 2026-12-10, orchestrator: built. `web/src/lib/clipboard.ts` `copyText` tries `navigator.clipboard`, then a hidden textarea with `execCommand("copy")`, and never rejects. Copy path, Copy link and the sign-in link dialog all use it; the App adapter shows a short `role="status"` toast (`Toast.svelte`, cleared after 2 s, separate from the notice banner) with "Copied" / "Couldn't copy" (en, de). The dialog's own inline status and its two messages are gone. Unit tests cover missing, rejecting and working clipboards; an App test covers "Couldn't copy". Hand check in Firefox and Chromium over plain http still to do.

## Comments

- 2026-12-13, status check: the code has landed; only the hand check is left. An agent can do it, so the status stays ready-for-agent.

- 2026-12-14, orchestrator: hand check passed over `http://172.17.0.1:<port>` (not a secure context, no `navigator.clipboard`) in Chromium and Firefox: Copy path and Copy link put the right text on the clipboard and show "Copied". Done.
