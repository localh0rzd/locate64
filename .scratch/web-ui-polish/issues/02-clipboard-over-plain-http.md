# 02: Copying works over plain http, with a toast

**What to build:** Every copy in the web UI (Copy path, Copy link, the sign-in link dialog) works when the page is served over plain `http://` on a LAN address, where `navigator.clipboard` is missing: fall back to a hidden textarea and `document.execCommand("copy")`. Each copy shows a short toast, "Copied" or "Couldn't copy", so a failure is never silent. One shared helper; `host.ts` and `SignInLinkDialog.svelte` use it. See spec, Clipboard.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Unit test of the helper with `navigator.clipboard` undefined, rejecting, and working
- [ ] Toast shown on success and on failure, localized (en, de)
- [ ] Hand check: Copy path over `http://<lan-ip>:26464` in Firefox and Chromium
