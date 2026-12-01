# 06: `-ffmpeg` image variant

**What to build:** A variant adding a static ffmpeg in `/usr/local/bin`, tagged with a `-ffmpeg` suffix (story 16).

**Blocked by:** 04; external prerequisite: `.scratch/content-access/issues/05` (ffmpeg probing)

**Status:** done

- [x] The `-ffmpeg` image reports ffmpeg present at start-up; the plain image reports it absent
- [x] A fixture video gets a thumbnail in the `-ffmpeg` image

## Comments

- Decision: the ffmpeg is BtbN/FFmpeg-Builds' LGPL build of the FFmpeg 8.1 branch (`n8.1.3-27-g8dca1586f4`, release `autobuild-2026-10-31-12-59`, a month-end tag BtbN keeps), pinned by SHA-256 with `ADD --checksum` for amd64 and arm64. It links glibc dynamically (static codecs only), so the `-ffmpeg` variant is the `ffmpeg` Dockerfile stage on `gcr.io/distroless/cc-debian12:nonroot` rather than `distroless/static`; the locate64 binary is unchanged. Why not a fully static build: those are GPL (johnvansickle.com) with URLs that move to `old-releases/` when superseded, which breaks rebuilds. The image carries `/usr/share/doc/ffmpeg/{LICENSE.txt,SOURCE}`.
- Start-up now logs `ffmpeg found: <path>` (in `video::probe`), asserted by `scripts/docker-smoke-ffmpeg.sh`.

Done (2026-12-01): `-ffmpeg` variant on distroless/cc-debian12 with a pinned LGPL BtbN ffmpeg 8.1 build (sha256 per arch), licence and SOURCE under /usr/share/doc/ffmpeg; start-up logs ffmpeg presence with its path; scripts/docker-smoke-ffmpeg.sh checks both variants (presence log, video thumbnail) and runs in CI; docs/deployment.md covers the variant.
