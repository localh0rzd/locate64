# One Public URL, a complete address, replaces `oidc_external_url`

Hit links, sign-in links and the single sign-on callback all need the address people use to reach the Server, which behind a reverse proxy or port forward the Server cannot see. We keep one Server-wide **Public URL** for all of them, set by the Admin in Settings or with the `public_url` seed key, and it is the complete address people open (scheme, host, port and any path): nothing is appended to it. When it is empty, the web UI uses the address in the browser and the desktop GUI the Server address it is connected to.

## Considered Options

- **Keep `oidc_external_url` (scheme and host; the Server appends its base path) and add a second setting for links**: rejected. Two settings for the same fact drift apart, and the Admin has to know which feature reads which.
- **Scheme and host only, base path appended, as `oidc_external_url` did**: rejected. A proxy often publishes the Server under a different path than the Server's own base path (`https://example.com/files/` → `http://nas:26464/`), and appending the inside path gives a wrong address.
- **Always use the browser's address, no setting**: rejected. An Admin on a LAN address would copy Hit links that do not work for anyone outside, and the desktop GUI has no browser address at all.

## Consequences

- `oidc_external_url` is still read as an alias: its value plus the base path becomes the Public URL, so existing setups behave as before. `oidc_redirect_url` still wins for the callback alone.
- A Public URL that is set wins over the browser's address, even when the Admin is browsing over the LAN.
- Clients learn the Public URL from the Server, so the desktop GUI and the web UI build the same Hit link for the same Hit.
