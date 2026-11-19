# 13: Obtain code-signing certificates and set CI secrets

**What to build:** Obtain an Apple Developer ID (signing + notarization) and a Windows Authenticode certificate, and add them as CI secrets in the names the pipeline expects. Agents can't do this (accounts, payment, identity verification).

**Blocked by:** None

**Status:** wontfix

- [ ] Apple Developer ID certificate and notarization credentials stored as secrets
- [ ] Windows Authenticode certificate stored as a secret
- [ ] A signed test release passes Gatekeeper and SmartScreen checks

## Comments

- 2026-11-19, maintainer: Not needed for now. Signed releases are out of scope; the pipeline (issues 09, 11) already skips signing with a warning when the secrets are absent.
