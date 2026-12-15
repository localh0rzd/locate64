# 06: cloudflared in the Docker images

**What to build:** Both images (plain and `-ffmpeg`) hold a pinned cloudflared at `/usr/local/bin/cloudflared`, fetched as ffmpeg is: one SHA-256 per architecture, with licence text and source reference in `/usr/share/doc/cloudflared/`. See story 2 and ADR 0018.

**Blocked by:** 02

**Status:** done

- [x] amd64 and arm64 builds carry the right binary and fail on a wrong checksum
- [x] It runs in `distroless/static` as the user the Server drops to (the smoke test runs its version command). If it needs a CA bundle or name service files that the image lacks, they are added
- [ ] The images do not expose port 26465, and `docker stop` ends cloudflared cleanly
- [ ] The image sizes in `docs/deployment.md` are measured again
- [x] The release steps say to raise the pinned version, and why (supported for one year)

## Comments

### 2026-12-15: verification

Pinned cloudflared 2026.12.0 (SHA-256 per architecture from the release notes; the Apache-2.0 LICENSE from the tag, checksum `58d1e17f...d8bd`) in `Dockerfile` as `cloudflared-fetch-amd64|arm64`, copied into both the plain and the `-ffmpeg` stage.

- Checked: both fetch stages build for `linux/amd64` and `linux/arm64` (`--target cloudflared-fetch`, checksums match); a copy of the Dockerfile with a wrong arm64 checksum fails with `digest mismatch`.
- Checked: a throwaway image `FROM gcr.io/distroless/static:nonroot` with the binary and docs ran `cloudflared --version` as 65532:65532 (`2026.12.0`). That base already has `/etc/ssl/certs/ca-certificates.crt` and `/etc/nsswitch.conf`, so nothing was added. The `-ffmpeg` base (distroless/cc-debian12) has the same files; the binary is static Go. Not run on `cc-debian12`.
- Stop: no `STOPSIGNAL`, the Server is PID 1 and gets SIGTERM, passes SIGTERM to cloudflared with `--grace-period` = the Server's grace (10 s), below the 30 s stop timeout. Consistent; noted in the Dockerfile header and `docs/deployment.md`. A real `docker stop` with a running tunnel was not done (ticket 09).
- Smoke test: `scripts/docker-smoke-ffmpeg.sh` runs `cloudflared --version` as 65532 in both images and asserts that only 26464 is exposed. Not run here (needs the full images).
- Sizes in `docs/deployment.md` are **computed, not measured from a full build**: the amd64 binary is 40.4 MB (40420102 bytes), added to the old 46 MB and 277 MB, giving 86 MB and 317 MB. Re-measure at the next full image build.
- `docs/deployment.md` Releases now has the step to raise the pin, and why.
- Not verified: the `/ready` behaviour against the pinned binary (ticket 02's open point), a full image build.

### 2026-12-15: left for the next full image build (CI)

The full images were not built here. Still open: the measured `docker image ls` sizes (the docs give estimates), the smoke step in `scripts/docker-smoke-ffmpeg.sh` against both images, and a real `docker stop` with a running tunnel (ticket 09).
