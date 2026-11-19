# 10: GHCR publishing with tags, signatures and SBOM

**What to build:** Publish both image variants with `docker buildx` to GHCR on release tags, with semver tags (`1`, `1.2`, `1.2.3`, `latest`, and `-ffmpeg` equivalents), cosign keyless signatures and an SBOM attestation (stories 23–24).

**Blocked by:** 04, 06, 09

**Status:** ready-for-agent

- [ ] A test tag in a fork publishes the expected tags for both variants
- [ ] `cosign verify` succeeds and the SBOM attestation is present
