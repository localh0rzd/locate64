# 06: cloudflared in the Docker images

**What to build:** Both images (plain and `-ffmpeg`) hold a pinned cloudflared at `/usr/local/bin/cloudflared`, fetched as ffmpeg is: one SHA-256 per architecture, with licence text and source reference in `/usr/share/doc/cloudflared/`. See story 2 and ADR 0018.

**Blocked by:** 02

**Status:** ready-for-agent

- [ ] amd64 and arm64 builds carry the right binary and fail on a wrong checksum
- [ ] It runs in `distroless/static` as the user the Server drops to (the smoke test runs its version command). If it needs a CA bundle or name service files that the image lacks, they are added
- [ ] The images do not expose port 26465, and `docker stop` ends cloudflared cleanly
- [ ] The image sizes in `docs/deployment.md` are measured again
- [ ] The release steps say to raise the pinned version, and why (supported for one year)
