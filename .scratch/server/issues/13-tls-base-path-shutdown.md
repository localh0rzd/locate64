# 13: TLS, self-signed first run, base path, HTTP/2 and graceful shutdown

**What to build:** Deployment behaviour (stories 7–12). rustls with configured cert/key; without one, a self-signed certificate is generated on first run, persisted in the data directory, and its SHA-256 fingerprint logged. `--insecure-http` serves plain HTTP. An optional base path prefixes every route including `/healthz`. HTTP/2 is served under TLS. Shutdown stops accepting, cancels in-flight searches and finishes or aborts Updates without corrupting an Index.

**Blocked by:** 07

**Status:** ready-for-agent

- [ ] Configured cert/key are used; a client trusting that CA connects
- [ ] First run without a cert generates one, logs its fingerprint, and reuses it on restart
- [ ] `--insecure-http` serves plain HTTP
- [ ] With a base path, every route works under it and not at the root
- [ ] An NDJSON stream and its cancel work over HTTP/2
- [ ] Shutdown during an Update leaves the previous Index version intact and usable after restart
- [ ] Under TLS the session cookie carries `Secure` (deferred from 03; see the NOTE at the cookie builder)
