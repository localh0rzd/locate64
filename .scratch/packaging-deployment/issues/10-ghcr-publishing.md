# 10: GHCR publishing with tags, signatures and SBOM

**What to build:** Publish both image variants with `docker buildx` to GHCR on release tags, with semver tags (`1`, `1.2`, `1.2.3`, `latest`, and `-ffmpeg` equivalents), cosign keyless signatures and an SBOM attestation (stories 23–24).

**Blocked by:** 04, 06, 09

**Status:** ready-for-human

- [ ] A test tag in a fork publishes the expected tags for both variants
- [ ] `cosign verify` succeeds and the SBOM attestation is present

## Comments

- 2026-12-02: Added an `image` job to `.github/workflows/release.yml` (tag pushes only, after `check` and `build`): a plain/ffmpeg matrix, multi-arch `docker/build-push-action` with BuildKit `sbom: true` and `provenance: mode=max`, then `cosign sign --yes` on the pushed digest. Tags come from `scripts/image-tags.sh`, tested by `scripts/test-image-tags.sh` (new CI job `image-tags`; also run in the publish job). Pre-releases publish only their full version; 0.x publishes no floating `0`. `docs/deployment.md` ("Container images") has the tag table, the fork-tag check and the `cosign verify` / `imagetools inspect` commands. Actions use major-version tags (`@v3`), as the rest of the workflows do, not commit SHAs.
- Not verified here: the checkboxes above stay open. The real push to GHCR, the cosign signature (`cosign verify`) and the SBOM attestation need a tag push in a fork; no `actionlint`, `cosign` or registry access was available (the workflow was only parsed as YAML). The SBOM is a BuildKit attestation read with `imagetools inspect`, not a cosign attestation (`cosign verify-attestation` will not show it).
- 2026-12-02 (review fixes): the SBOM is now also a cosign-signed SPDX attestation (anchore/sbom-action, then `cosign attest --type spdxjson`; BuildKit's SBOM and provenance stay). Floating tags never move backwards (`scripts/image-tags.sh` reads the existing `v*` tags; the job fetches full history). `check` rejects `+`, `image` needs `publish`, GHA build cache per variant, OCI version label without `v`. Docs: package visibility (Public), `docker login`, `verify-attestation`, case-insensitive identity regexp, fork check with a plain release tag. Still unverified without a fork tag push: the publish, `cosign verify`, `verify-attestation`, and the GHA workflow itself (no actionlint).
